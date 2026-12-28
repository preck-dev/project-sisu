// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The seam between Servo's scripting crates and the JavaScript engine.
//!
//! Servo's scripting crates name this crate `js` in their manifests, so every `use js::…` in
//! their files resolves here.
//!
//! - With the feature `spidermonkey`, this crate passes SpiderMonkey through unchanged: it
//!   re-exports `mozjs` whole, macros included.
//! - With the feature `boa`, which is on by default, and without `spidermonkey`, it offers the
//!   same paths and names on top of Boa, as far as the first slice of the stand-in goes (see the
//!   `boa` module).
//!
//! If both features are on, `spidermonkey` wins and the Boa side is not compiled in, because the
//! two sides use the same names. Cargo features add up, and a build of the whole workspace with
//! `--all-features` must not fail for that.

#[cfg(feature = "spidermonkey")]
pub use mozjs::*;

#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
mod boa;

#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
pub use boa::*;

/// A piece of generated glue that the Boa back end of the binding generator has not written yet.
///
/// `js::boa_stub!("what", "issue N")` expands to a `panic!` that says what is missing and which issue of
/// `docs/design/boa-swap/milestone-3.md` writes it, so a stub compiles wherever the code around it does and
/// fails loudly, naming its cause, if it is ever run. It has the type `!`, so it stands for an expression of
/// any type, and for the body of a function of any signature.
///
/// The name `boa_stub!` is the marker that `docs/design/boa-swap/measure/stub_count.py <output directory>`
/// counts in the generator's output (decision D3 of the milestone's document): the count only falls, and
/// each issue that writes a conversion removes its stubs. A stub that stays for a later milestone says so
/// in its second string (`"6a"` and `"6e"`).
///
/// The macro is the same under both engines, because the generator's text names it by one path.
///
/// ```should_panic
/// fn answer() -> u32 {
///     js::boa_stub!("the answer", "issue 99")
/// }
/// answer();
/// ```
#[macro_export]
macro_rules! boa_stub {
    ($what:literal, $issue:literal) => {
        panic!(
            "js::boa_stub!: {} is not written for Boa yet ({})",
            $what, $issue
        )
    };
}

/// The message of a stub that script can reach, which throws a `NotSupportedError` with it and does not panic
/// (decision D6 of `docs/design/boa-swap/milestone-5.md`).
///
/// `js::boa_stub_message!("what", "6d")` is a `&'static str` that says what is missing and names the milestone of the
/// plan that ports it. The caller makes the exception, because `NotSupportedError` is a `DOMException`, which this
/// crate has none of. `stub_count.py --scripting` counts it as it counts [`boa_stub!`].
///
/// ```
/// assert_eq!(
///     js::boa_stub_message!("the answer", "6d"),
///     "the answer is not written for Boa yet (milestone 6d)"
/// );
/// ```
#[macro_export]
macro_rules! boa_stub_message {
    ($what:literal, $milestone:literal) => {
        concat!(
            $what,
            " is not written for Boa yet (milestone ",
            $milestone,
            ")"
        )
    };
}

/// Writes the methods of the engine's trace trait for a type that is traced by hand, in the
/// shape of Boa's `custom_trace!` (`core/gc/src/trace.rs`), so that one text compiles against
/// either engine's trait (decision D2 of `docs/design/boa-swap/milestone-2.md`).
///
/// `this` names `&self`, and `mark` is a function that reports one field. The body calls
/// `mark(&this.field)` for every field that holds something the collector must see, in the order
/// in which they were traced before. Everything that is passed to `mark` must be `Traceable`.
///
/// ```ignore
/// unsafe impl js::gc::Traceable for Pair {
///     js::custom_trace!(this, mark, {
///         mark(&this.first);
///         mark(&this.second);
///     });
/// }
/// js::impl_finalize!(Pair);
/// ```
///
/// - **With `spidermonkey`** it expands to
///
///   ```ignore
///   #[inline]
///   unsafe fn trace(&self, tracer: *mut js::jsapi::JSTracer) { /* mark(x) is x.trace(tracer) */ }
///   ```
///
/// - **With `boa`** it is Boa's own `custom_trace!`: the three methods of `Trace` (`trace`,
///   `trace_non_roots` and `run_finalizer`), with the body written into each. A type that
///   implements `Trace` must also implement `Finalize`, which [`impl_finalize!`] writes on Boa and
///   leaves out on SpiderMonkey.
///
/// `mark` takes a `&dyn Traceable`, as Boa's does, so that it can be called on fields of
/// different types.
///
/// # A field that is only `CustomTraceable`
///
/// A field whose type has a trait of its own for tracing (`script_bindings`' `CustomTraceable`,
/// which a foreign type can have where it cannot have the engine's) is not `Traceable`, so
/// `mark` cannot take it. A second form names that trait and a second function:
///
/// ```ignore
/// js::custom_trace!(this, mark, mark_custom: crate::CustomTraceable, {
///     mark(&this.first);
///     mark_custom(&this.second);
/// });
/// ```
///
/// `mark_custom` takes a `&dyn CustomTraceable` and calls its `trace` with the tracer on
/// SpiderMonkey, as `<dyn CustomTraceable>::trace(x, tracer)` does today. On Boa the trait must
/// have the three methods of Boa's `Trace` (it need not have `Finalize` as a supertrait), and
/// `mark_custom` calls the one that the method it is in stands for. This is what
/// `#[custom_trace]` of `#[derive(JSTraceable)]` writes.
///
/// # The forms that name the tracer
///
/// `js::custom_trace!(this, mark, tracer, { … })` and
/// `js::custom_trace!(this, mark, tracer, mark_custom: Trait, { … })` are the same two forms with
/// the name that the tracer has on SpiderMonkey, for [`trace_field!`], which only
/// `#[derive(JSTraceable)]` calls. On Boa the name is not used.
#[cfg(not(all(feature = "boa", not(feature = "spidermonkey"))))]
#[macro_export]
macro_rules! custom_trace {
    ($this:ident, $marker:ident, $custom:ident: $custom_trait:path, $body:expr) => {
        $crate::custom_trace!($this, $marker, tracer, $custom: $custom_trait, $body);
    };
    ($this:ident, $marker:ident, $body:expr) => {
        $crate::custom_trace!($this, $marker, tracer, $body);
    };
    ($this:ident, $marker:ident, $tracer:ident, $custom:ident: $custom_trait:path, $body:expr) => {
        #[inline]
        unsafe fn trace(&self, $tracer: *mut $crate::jsapi::JSTracer) {
            // A body that marks nothing does not use these.
            #[allow(unused_variables)]
            let $this = self;
            #[allow(unused_variables)]
            let $marker = |it: &dyn $crate::gc::Traceable| {
                // SAFETY: the implementor must report every field, as with a hand-written
                // `trace`; the tracer is the one that the collector passed in.
                unsafe {
                    $crate::gc::Traceable::trace(it, $tracer);
                }
            };
            #[allow(unused_variables)]
            let $custom = |it: &dyn $custom_trait| {
                // SAFETY: as above.
                unsafe {
                    <dyn $custom_trait>::trace(it, $tracer);
                }
            };
            $body
        }
    };
    ($this:ident, $marker:ident, $tracer:ident, $body:expr) => {
        #[inline]
        unsafe fn trace(&self, $tracer: *mut $crate::jsapi::JSTracer) {
            // A body that marks nothing does not use these.
            #[allow(unused_variables)]
            let $this = self;
            #[allow(unused_variables)]
            let $marker = |it: &dyn $crate::gc::Traceable| {
                // SAFETY: the implementor must report every field, as with a hand-written
                // `trace`; the tracer is the one that the collector passed in.
                unsafe {
                    $crate::gc::Traceable::trace(it, $tracer);
                }
            };
            $body
        }
    };
}

/// Reports one field of a struct that `#[derive(JSTraceable)]` writes, in the body of
/// `custom_trace!` (the forms of it that name the tracer). Only the derive calls it.
///
/// - **With `spidermonkey`** it is the call that the derive wrote before this macro was there:
///   `field.trace(tracer)`, as a method call, with `Traceable` in scope. A method call and not
///   `mark(field)`: it finds `CustomTrace` of `mozjs` if the module that the derive is used in
///   has it in scope (the structs that the binding generator writes for dictionaries do), and it
///   dereferences (`Arc<AtomicBool>`, `RootedCallback<T>`), which a function that takes a
///   `&dyn Traceable` does not.
/// - **With `boa`** it is `mark(field)`.
#[cfg(not(all(feature = "boa", not(feature = "spidermonkey"))))]
#[macro_export]
macro_rules! trace_field {
    ($marker:ident, $tracer:ident, $field:expr) => {{
        #[allow(unused_imports)]
        use $crate::gc::Traceable as _;
        // SAFETY: the same promise as `mark` makes above: the field is one of the struct's.
        #[allow(unused_unsafe)]
        unsafe {
            $field.trace($tracer);
        }
    }};
}

/// The Boa side of `trace_field!`; the documentation is on the other definition.
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
#[macro_export]
macro_rules! trace_field {
    ($marker:ident, $tracer:ident, $field:expr) => {
        $marker($field);
    };
}

/// The Boa side of `custom_trace!`: Boa's own macro for the usual form, and the same three
/// methods written out for the form that names a `CustomTraceable` trait, which Boa's macro has
/// no counterpart for. The documentation is on the other definition, which is the one that
/// `rustdoc` shows.
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
#[macro_export]
macro_rules! custom_trace {
    ($this:ident, $marker:ident, $custom:ident: $custom_trait:path, $body:expr) => {
        $crate::custom_trace!($this, $marker, tracer, $custom: $custom_trait, $body);
    };
    ($this:ident, $marker:ident, $tracer:ident, $custom:ident: $custom_trait:path, $body:expr) => {
        #[inline]
        #[allow(unused_variables)]
        unsafe fn trace(&self, $tracer: &mut $crate::gc::Tracer) {
            // Both closures use the one tracer, and they are alive at the same time, which two
            // `&mut` captures would not allow. A pointer is copied into each; the calls are one
            // after the other, so no two `&mut` made from it are alive at once.
            let tracer: *mut $crate::gc::Tracer = $tracer;
            #[allow(unused_variables, unused_mut)]
            let mut $marker = |it: &dyn $crate::gc::Trace| {
                // SAFETY: the implementor must report every field; the tracer is the one that
                // the collector passed in, and nothing else uses it during this call.
                unsafe {
                    $crate::gc::Trace::trace(it, &mut *tracer);
                }
            };
            #[allow(unused_variables, unused_mut)]
            let mut $custom = |it: &dyn $custom_trait| {
                // SAFETY: as above.
                unsafe {
                    <dyn $custom_trait>::trace(it, &mut *tracer);
                }
            };
            #[allow(unused_variables)]
            let $this = self;
            $body
        }
        #[inline]
        unsafe fn trace_non_roots(&self) {
            #[allow(unused_variables)]
            fn $marker<T: $crate::gc::Trace + ?Sized>(it: &T) {
                // SAFETY: the implementor must report every field.
                unsafe {
                    $crate::gc::Trace::trace_non_roots(it);
                }
            }
            #[allow(unused_variables)]
            fn $custom<T: $custom_trait + ?Sized>(it: &T) {
                // SAFETY: as above.
                unsafe {
                    <T as $custom_trait>::trace_non_roots(it);
                }
            }
            #[allow(unused_variables)]
            let $this = self;
            $body
        }
        #[inline]
        fn run_finalizer(&self) {
            #[allow(unused_variables)]
            fn $marker<T: $crate::gc::Trace + ?Sized>(it: &T) {
                $crate::gc::Trace::run_finalizer(it);
            }
            #[allow(unused_variables)]
            fn $custom<T: $custom_trait + ?Sized>(it: &T) {
                <T as $custom_trait>::run_finalizer(it);
            }
            // Boa's own macro calls `Finalize::finalize(self)` here. This form does not: the types
            // that it is written for include foreign ones (`Box<T>`, `Sender<T>`, a stylesheet
            // set) that cannot have a `Finalize` of ours, and the ones that have `Finalize` have
            // it from `impl_finalize!`, which is empty.
            #[allow(unused_variables)]
            let $this = self;
            $body
        }
    };
    ($this:ident, $marker:ident, $body:expr) => {
        $crate::gc::__boa_custom_trace!($this, $marker, $body);
    };
    // The forms that the derive uses, which name the tracer for `trace_field!` on SpiderMonkey.
    // Boa's `mark` is a function, and the tracer is not needed by name.
    ($this:ident, $marker:ident, $tracer:ident, $body:expr) => {
        $crate::gc::__boa_custom_trace!($this, $marker, $body);
    };
}

/// Writes `impl Finalize for Type {}` on Boa, whose `Trace` has `Finalize` as a supertrait, and
/// nothing on SpiderMonkey, which has no such trait. Written once, it makes one text compile
/// against both engines.
///
/// ```ignore
/// unsafe impl js::gc::Traceable for Pair {
///     js::custom_trace!(this, mark, { /* ... */ });
/// }
/// js::impl_finalize!(Pair);
/// ```
///
/// A type with generics or a `where` clause gives them in brackets before the type, as
/// `#[derive(JSTraceable)]` does: `js::impl_finalize!([<T: Traceable>] [where T: Clone] Pair<T>);`
/// (each bracket may be empty). The impl says that the finalizer is empty
/// (`boa_gc::empty_finalize!`), so Boa's collector need not count again for it; a type that has
/// something to do when it is collected writes the `Finalize` by hand on Boa and leaves this out.
#[cfg(not(all(feature = "boa", not(feature = "spidermonkey"))))]
#[macro_export]
macro_rules! impl_finalize {
    ($($anything:tt)*) => {};
}

/// The Boa side of `impl_finalize!`; the documentation is on the other definition.
#[cfg(all(feature = "boa", not(feature = "spidermonkey")))]
#[macro_export]
macro_rules! impl_finalize {
    ([$($generics:tt)*] [$($where_clause:tt)*] $ty:ty) => {
        impl $($generics)* $crate::gc::Finalize for $ty $($where_clause)* {
            $crate::gc::__boa_empty_finalize!();
        }
    };
    ($ty:ty) => {
        impl $crate::gc::Finalize for $ty {
            $crate::gc::__boa_empty_finalize!();
        }
    };
}

/// Writes the promises of a DOM struct on Boa (`js::dom::DomStruct`, and compile-time assertions
/// about its layout), and nothing on SpiderMonkey. `#[dom_struct]` calls it for every struct, so
/// that the proc-macro crate needs no feature; code does not call it by hand. The documentation
/// is with the Boa side (`preck/js/src/boa/dom/macros.rs`).
#[cfg(not(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
)))]
#[macro_export]
macro_rules! dom_struct_impl {
    ($($anything:tt)*) => {};
}
