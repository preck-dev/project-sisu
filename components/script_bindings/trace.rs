/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::OnceCell;
use std::fmt::Display;
use std::hash::{BuildHasher, Hash};
use std::marker::PhantomData;
use std::mem;
use std::ops::{Deref, DerefMut};

use atomic_refcell::AtomicRefCell;
use crossbeam_channel::Sender;
use html5ever::interface::{Tracer as HtmlTracer, TreeSink};
use html5ever::tokenizer::{TokenSink, Tokenizer};
use html5ever::tree_builder::TreeBuilder;
use indexmap::IndexMap;
use js::gc::{GCMethods, Handle};
use js::glue::CallObjectTracer;
use js::jsapi::{GCTraceKindToAscii, Heap, JSObject, JSTracer, TraceKind};
use malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use parking_lot::RwLock;
use servo_arc::Arc as ServoArc;
use servo_base::text::{Utf8CodeUnits, Utf16CodeUnits};
use smallvec::{Array, SmallVec};
use style::author_styles::AuthorStyles;
use style::stylesheet_set::{AuthorStylesheetSet, DocumentStylesheetSet};
use tendril::TendrilSink;
use tendril::fmt::UTF8;
use tendril::stream::LossyDecoder;
#[cfg(feature = "webxr")]
use webxr_api::{Finger, Hand};
use xml5ever::interface::TreeSink as XmlTreeSink;
use xml5ever::tokenizer::XmlTokenizer;
use xml5ever::tree_builder::{Tracer as XmlTracer, XmlTreeBuilder};

use crate::JSTraceable;
use crate::error::Error;
use crate::reflector::Reflector;
use crate::str::USVString;
use crate::tasks::TaskBox;

// The two impls of `CustomTraceable` for html5ever's tree builders that Boa needs written another way, and what
// else of this file Boa has no counterpart for (milestone 3, issue 6 of docs/design/boa-swap/milestone-3.md).
#[cfg(not(feature = "spidermonkey"))]
#[path = "boa/trace.rs"]
mod boa;

// SpiderMonkey's tracer. Boa's collector calls `Trace`, and no function there reports a reflector.
#[cfg(feature = "spidermonkey")]
/// Trace the `JSObject` held by `reflector`.
///
/// # Safety
/// tracer must point to a valid, non-null JS tracer.
pub unsafe fn trace_reflector<T>(
    tracer: *mut JSTracer,
    description: &str,
    reflector: &Reflector<T>,
) {
    trace!("tracing reflector {}", description);
    unsafe { trace_object(tracer, description, reflector.rootable()) }
}

// As above.
#[cfg(feature = "spidermonkey")]
/// Trace a `JSObject`.
///
/// # Safety
/// tracer must point to a valid, non-null JS tracer.
pub(crate) unsafe fn trace_object(
    tracer: *mut JSTracer,
    description: &str,
    obj: &Heap<*mut JSObject>,
) {
    unsafe {
        trace!("tracing {}", description);
        CallObjectTracer(
            tracer,
            obj.ptr.get() as *mut _,
            GCTraceKindToAscii(TraceKind::Object),
        );
    }
}

/// For use on non-jsmanaged types
/// Use #[derive(JSTraceable)] on JS managed types
macro_rules! unsafe_no_jsmanaged_fields(
    ($($ty:ty),+) => (
        $(
            #[expect(unsafe_code)]
            unsafe impl crate::JSTraceable for $ty {
                ::js::custom_trace!(this, mark, {
                    // Do nothing
                });
            }
            ::js::impl_finalize!($ty);
        )+
    );
);

unsafe_no_jsmanaged_fields!(USVString);
unsafe_no_jsmanaged_fields!(crate::str::CodeUnits<std::sync::Arc<[u16]>>);
unsafe_no_jsmanaged_fields!(Error);
unsafe_no_jsmanaged_fields!(Box<dyn TaskBox>);

/// A trait to allow tracing only DOM sub-objects.
///
/// Written with `js::custom_trace!`, which gives it the one method below on SpiderMonkey. On Boa
/// (milestone 3) the trait has the three methods of Boa's `Trace` instead, and `mark_custom` of
/// `js::custom_trace!(this, mark, mark_custom: CustomTraceable, { … })` calls them; it needs
/// no `Finalize`, which a foreign type cannot have. See
/// `docs/design/boa-swap/dom-structs.md`.
///
/// # Safety
///
/// This trait is unsafe; if it is implemented incorrectly, the GC may end up collecting objects
/// that are still reachable.
pub unsafe trait CustomTraceable {
    /// Trace `self`.
    ///
    /// # Safety
    ///
    /// The `JSTracer` argument must point to a valid `JSTracer` in memory. In addition,
    /// implementors of this method must ensure that all active objects are properly traced
    /// or else the garbage collector may end up collecting objects that are still reachable.
    #[cfg(feature = "spidermonkey")]
    unsafe fn trace(&self, trc: *mut JSTracer);

    /// Trace `self`: the first of the three methods of Boa's `Trace`, which is what
    /// `js::custom_trace!` writes there.
    ///
    /// # Safety
    ///
    /// As above, with the tracer of Boa's collector.
    #[cfg(not(feature = "spidermonkey"))]
    unsafe fn trace(&self, tracer: &mut js::gc::Tracer);

    /// The second of the three: report what `self` holds that is not a root.
    ///
    /// # Safety
    ///
    /// As above.
    #[cfg(not(feature = "spidermonkey"))]
    unsafe fn trace_non_roots(&self);

    /// The third: the finalizer of what `self` holds.
    #[cfg(not(feature = "spidermonkey"))]
    fn run_finalizer(&self);
}

unsafe impl<T: CustomTraceable> CustomTraceable for Box<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark_custom(&**this);
    });
}

unsafe impl<T: JSTraceable> CustomTraceable for OnceCell<T> {
    js::custom_trace!(this, mark, {
        if let Some(value) = this.get() {
            mark(value);
        }
    });
}

// The impls of this trait for types of other crates use the form of `js::custom_trace!` that names a
// `CustomTraceable` trait, on both engines: on Boa the plain form also calls `Finalize` of the type, which a
// foreign type cannot have.
unsafe impl<T> CustomTraceable for Sender<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {});
}

// On Boa a shared owner reports what it holds only while it is the only owner, as `Rc` and `Arc` do in `boa_gc`
// (`std_types.rs` there). A handle inside that two owners report is found twice, which hides an owner that the
// collector does not see, and the target is freed under it. While it is shared, what it holds stays alive.
// SpiderMonkey counts nothing, and has to be told of it by every owner.
unsafe impl<T: JSTraceable> CustomTraceable for ServoArc<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        if cfg!(feature = "spidermonkey") || this.is_unique() {
            mark(&**this);
        }
    });
}

unsafe impl<T: JSTraceable> CustomTraceable for RwLock<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark(&*this.read());
    });
}

unsafe impl<T: JSTraceable> CustomTraceable for AtomicRefCell<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark(&*this.borrow());
    });
}

unsafe impl<T: JSTraceable + Eq + Hash> CustomTraceable for indexmap::IndexSet<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        for e in this.iter() {
            mark(e);
        }
    });
}

// XXXManishearth Check if the following three are optimized to no-ops
// if e.trace() is a no-op (e.g it is an unsafe_no_jsmanaged_fields type)
unsafe impl<T: JSTraceable + 'static, const N: usize> CustomTraceable for SmallVec<[T; N]> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        for e in this.iter() {
            mark(e);
        }
    });
}

unsafe impl<K, V, S> CustomTraceable for IndexMap<K, V, S>
where
    K: Hash + Eq + JSTraceable,
    V: JSTraceable,
    S: BuildHasher,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        for (k, v) in this {
            mark(k);
            mark(v);
        }
    });
}

unsafe impl<S> CustomTraceable for DocumentStylesheetSet<S>
where
    S: JSTraceable + ::style::stylesheets::StylesheetInDocument + PartialEq + 'static,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        for (s, _origin) in this.iter() {
            mark(s);
        }
    });
}

unsafe impl<S> CustomTraceable for AuthorStylesheetSet<S>
where
    S: JSTraceable + ::style::stylesheets::StylesheetInDocument + PartialEq + 'static,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        for s in this.iter() {
            mark(s);
        }
    });
}

unsafe impl<S> CustomTraceable for AuthorStyles<S>
where
    S: JSTraceable + ::style::stylesheets::StylesheetInDocument + PartialEq + 'static,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark_custom(&this.stylesheets);
    });
}

unsafe impl<Sink> CustomTraceable for LossyDecoder<Sink>
where
    Sink: JSTraceable + TendrilSink<UTF8>,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark(this.inner_sink());
    });
}

#[cfg(feature = "webxr")]
unsafe impl<J> CustomTraceable for Hand<J>
where
    J: JSTraceable,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        // exhaustive match so we don't miss new fields
        let Hand {
            ref wrist,
            ref thumb_metacarpal,
            ref thumb_phalanx_proximal,
            ref thumb_phalanx_distal,
            ref thumb_phalanx_tip,
            ref index,
            ref middle,
            ref ring,
            ref little,
        } = *this;
        mark(wrist);
        mark(thumb_metacarpal);
        mark(thumb_phalanx_proximal);
        mark(thumb_phalanx_distal);
        mark(thumb_phalanx_tip);
        mark_custom(index);
        mark_custom(middle);
        mark_custom(ring);
        mark_custom(little);
    });
}

#[cfg(feature = "webxr")]
unsafe impl<J> CustomTraceable for Finger<J>
where
    J: JSTraceable,
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        // exhaustive match so we don't miss new fields
        let Finger {
            ref metacarpal,
            ref phalanx_proximal,
            ref phalanx_intermediate,
            ref phalanx_distal,
            ref phalanx_tip,
        } = *this;
        mark(metacarpal);
        mark(phalanx_proximal);
        mark(phalanx_intermediate);
        mark(phalanx_distal);
        mark(phalanx_tip);
    });
}

// html5ever's `Tracer` takes a `Fn`, which Boa's `mark` is not: the Boa versions of the next two impls are in
// `boa/trace.rs`.
#[cfg(feature = "spidermonkey")]
unsafe impl<Handle: JSTraceable + Clone, Sink: TreeSink<Handle = Handle> + JSTraceable>
    CustomTraceable for TreeBuilder<Handle, Sink>
{
    js::custom_trace!(this, mark, {
        // html5ever calls this for every handle that the tree builder holds.
        struct Tracer<'a, Handle, M>(&'a M, PhantomData<Handle>);

        impl<Handle: JSTraceable, M: Fn(&dyn JSTraceable)> HtmlTracer for Tracer<'_, Handle, M> {
            type Handle = Handle;
            fn trace_handle(&self, node: &Handle) {
                (self.0)(node);
            }
        }

        this.trace_handles(&Tracer::<Handle, _>(&mark, PhantomData));
        mark(&this.sink);
    });
}

#[expect(unsafe_code)]
unsafe impl<Handle: JSTraceable + Clone, Sink: TokenSink<Handle = Handle> + CustomTraceable>
    CustomTraceable for Tokenizer<Sink>
{
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark_custom(&this.sink);
    });
}

#[cfg(feature = "spidermonkey")]
#[expect(unsafe_code)]
unsafe impl<Handle: JSTraceable + Clone, Sink: JSTraceable + XmlTreeSink<Handle = Handle>>
    CustomTraceable for XmlTokenizer<XmlTreeBuilder<Handle, Sink>>
{
    js::custom_trace!(this, mark, {
        // html5ever calls this for every handle that the tree builder holds.
        struct Tracer<'a, Handle, M>(&'a M, PhantomData<Handle>);

        impl<Handle: JSTraceable, M: Fn(&dyn JSTraceable)> XmlTracer for Tracer<'_, Handle, M> {
            type Handle = Handle;
            fn trace_handle(&self, node: &Handle) {
                (self.0)(node);
            }
        }

        let tree_builder = &this.sink;
        tree_builder.trace_handles(&Tracer::<Handle, _>(&mark, PhantomData));
        mark(&tree_builder.sink);
    });
}

/// Roots any JSTraceable thing, at the cost of wrapping it in a Box.
/// Unlike the rooted! macro, the resulting RootedTraceableBox can be safely moved.
/// RootedTraceableBox is slower to create and drop than roots created by rooted!, due to the extra
/// allocations involved.
///
/// If you have a valid DomObject, use DomRoot.
/// If you have GC things like *mut JSObject or JSVal, or anything implementing Rootable, use rooted!.
/// If you have an arbitrary number of DomObjects to root, use rooted_vec!.
/// If your needs are not covered by the previous options, use RootedTraceableBox.
#[cfg_attr(crown, crown::unrooted_must_root_lint::allow_unrooted_interior)]
pub struct RootedTraceableBox<T: JSTraceable + 'static>(js::gc::RootedTraceableBox<T>);

unsafe impl<T: JSTraceable + 'static> JSTraceable for RootedTraceableBox<T> {
    js::custom_trace!(this, mark, {
        mark(&this.0);
    });
}

js::impl_finalize!([<T: JSTraceable + 'static>] [] RootedTraceableBox<T>);

impl<T: JSTraceable + 'static> RootedTraceableBox<T> {
    /// DomRoot a JSTraceable thing for the life of this RootedTraceableBox
    pub fn new(traceable: T) -> RootedTraceableBox<T> {
        Self(js::gc::RootedTraceableBox::new(traceable))
    }

    /// Consumes a boxed JSTraceable and roots it for the life of this RootedTraceableBox.
    pub fn from_box(boxed_traceable: Box<T>) -> RootedTraceableBox<T> {
        Self(js::gc::RootedTraceableBox::from_box(boxed_traceable))
    }

    pub fn into_box(self) -> Box<T> {
        self.0.into_box()
    }

    pub fn into_inner(self) -> T {
        *self.into_box()
    }
}

impl<T> RootedTraceableBox<Heap<T>>
where
    Heap<T>: JSTraceable + 'static,
    T: GCMethods + Copy,
{
    pub fn handle(&self) -> Handle<'_, T> {
        self.0.handle()
    }
}

impl<T: JSTraceable + MallocSizeOf> MallocSizeOf for RootedTraceableBox<T> {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        // Briefly resurrect the real Box value so we can rely on the existing calculations.
        // Then immediately forget about it again to avoid dropping the box.
        let inner = unsafe { Box::from_raw(self.0.ptr()) };
        let size = inner.size_of(ops);
        mem::forget(inner);
        size
    }
}

impl<T: JSTraceable + Default> Default for RootedTraceableBox<T> {
    fn default() -> RootedTraceableBox<T> {
        RootedTraceableBox::new(T::default())
    }
}

impl<T: JSTraceable> Deref for RootedTraceableBox<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.deref()
    }
}

impl<T: JSTraceable> DerefMut for RootedTraceableBox<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.deref_mut()
    }
}

/// Wrapper type for nop traceble
///
/// SAFETY: Inner type must not impl JSTraceable
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(crown, crown::trace_in_no_trace_lint::must_not_have_traceable)]
pub(crate) struct NoTrace<T>(pub(crate) T);

impl<T: Display> Display for NoTrace<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<T> From<T> for NoTrace<T> {
    fn from(item: T) -> Self {
        Self(item)
    }
}

#[expect(unsafe_code)]
unsafe impl<T> JSTraceable for NoTrace<T> {
    js::custom_trace!(this, mark, {});
}

js::impl_finalize!([<T>] [] NoTrace<T>);

impl<T: MallocSizeOf> MallocSizeOf for NoTrace<T> {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        self.0.size_of(ops)
    }
}

unsafe impl CustomTraceable for Utf8CodeUnits {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {});
}

unsafe impl CustomTraceable for Utf16CodeUnits {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {});
}

unsafe impl<T: CustomTraceable> CustomTraceable for Option<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        if let Some(value) = this {
            mark_custom(value);
        }
    });
}

/// A newtype wrapper for [`SmallVec`] that allows tracing its contents. This allows creating
/// [`SmallVec`]s of unrooted nodes on the stack that are contained within a containing
/// [`RootedTraceableBox`].
pub struct TraceableSmallVec<A: Array>(SmallVec<A>);

impl<A: Array> Default for TraceableSmallVec<A> {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl<A: Array> Deref for TraceableSmallVec<A> {
    type Target = SmallVec<A>;
    fn deref(&self) -> &SmallVec<A> {
        &self.0
    }
}

impl<A: Array> DerefMut for TraceableSmallVec<A> {
    fn deref_mut(&mut self) -> &mut SmallVec<A> {
        &mut self.0
    }
}

unsafe impl<A: Array> js::rust::Trace for TraceableSmallVec<A>
where
    A::Item: JSTraceable,
{
    js::custom_trace!(this, mark, {
        for value in this.0.iter() {
            mark(value);
        }
    });
}

js::impl_finalize!([<A: Array>] [] TraceableSmallVec<A>);
