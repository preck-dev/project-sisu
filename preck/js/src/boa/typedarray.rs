// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::typedarray` on Boa: the typed arrays and array buffers of `mozjs` 0.28, with the same names, over
//! Boa's own (milestone 3, issue 19 of `docs/design/boa-swap/milestone-3.md`).
//!
//! `TypedArray<T, S>` is a pointer to an object that is an `ArrayBuffer`, a typed array of one kind, or a view
//! of any kind, checked when it is made (`from`), with the storage of the pointer as a type parameter: a bare
//! `*mut JSObject` for what is rooted on the stack (`CustomAutoRooter`, the argument of a method) and a
//! `Box<Heap<*mut JSObject>>` for what is kept (`HeapArrayBuffer`, in a `RootedTraceableBox`).
//!
//! The rules for reading and writing the bytes are in `buffers.rs`: nothing is cached, a slice lives as long as a
//! `&NoGC`, a detached buffer has no bytes, and a view over a `SharedArrayBuffer` is not accepted by `from`.

use std::marker::PhantomData;
use std::ptr::{self, NonNull};

use boa_engine::builtins::typed_array::TypedArrayKind;

use super::buffers::{self, accepts_array_buffer, accepts_kind, accepts_view};
use super::context::{JSContext, NoGC};
use super::conversions::{ConversionResult, FromJSValConvertible, ToJSValConvertible};
use super::gc::{CustomTrace, Finalize, Heap, Keep, RootKind, Trace};
use super::jsapi::{JSObject, Type};
use super::rust::{HandleValue, MutableHandleObject, MutableHandleValue};

/// How the pointer to the object is stored. A bare pointer is for what is rooted on the stack; a boxed `Heap`
/// is for what is kept in a structure on the heap.
pub trait JSObjectStorage {
    fn as_raw(&self) -> *mut JSObject;
    fn from_raw(raw: *mut JSObject) -> Self;
}

impl JSObjectStorage for *mut JSObject {
    fn as_raw(&self) -> *mut JSObject {
        *self
    }

    fn from_raw(raw: *mut JSObject) -> Self {
        raw
    }
}

impl JSObjectStorage for Box<Heap<*mut JSObject>> {
    fn as_raw(&self) -> *mut JSObject {
        self.get()
    }

    fn from_raw(raw: *mut JSObject) -> Self {
        Heap::boxed(raw)
    }
}

impl<T: TypedArrayElement, S: JSObjectStorage> FromJSValConvertible for TypedArray<T, S> {
    type Config = ();

    fn from_jsval(
        _cx: &mut JSContext,
        value: HandleValue,
        _option: (),
    ) -> Result<ConversionResult<Self>, ()> {
        if value.get().is_object() {
            Self::from(value.get().to_object()).map(ConversionResult::Success)
        } else {
            Err(())
        }
    }
}

impl<T: TypedArrayElement, S: JSObjectStorage> ToJSValConvertible for TypedArray<T, S> {
    #[inline]
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        ToJSValConvertible::to_jsval(&self.object.as_raw(), cx, rval);
    }
}

/// What a typed array is made with.
pub enum CreateWith<'a, T: 'a> {
    /// That many elements, all zero.
    Length(usize),
    /// A copy of these.
    Slice(&'a [T]),
}

/// A typed array, an array buffer or a view: a pointer to the object, and nothing else. What is behind it is
/// found again by each call (`buffers.rs`, rule 2).
pub struct TypedArray<T: TypedArrayElement, S: JSObjectStorage> {
    object: S,
    marker: PhantomData<T>,
}

// SAFETY: it points at one object, and `keep` takes a counted handle to it.
unsafe impl<T> CustomTrace for TypedArray<T, *mut JSObject>
where
    T: TypedArrayElement,
{
    fn keep(&self) -> Keep {
        <*mut JSObject as RootKind>::keep(&self.object)
    }
}

impl<T: TypedArrayElement + 'static> Finalize for TypedArray<T, Box<Heap<*mut JSObject>>> {
    boa_gc::empty_finalize!();
}

// SAFETY: the one thing that it holds is the `Heap`, which reports its counted handle. A typed array outside
// Boa's collector is traced by nothing, and the handle is a root there; in an object of the collector it is
// reported with the object (`Heap`'s own `Trace`).
unsafe impl<T: TypedArrayElement + 'static> Trace for TypedArray<T, Box<Heap<*mut JSObject>>> {
    unsafe fn trace(&self, tracer: &mut boa_gc::Tracer) {
        // SAFETY: as for the caller, which is the collector.
        unsafe { Trace::trace(&*self.object, tracer) }
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: as above.
        unsafe { Trace::trace_non_roots(&*self.object) }
    }

    fn run_finalizer(&self) {
        boa_gc::finalize_one(self);
        Trace::run_finalizer(&*self.object);
    }
}

impl<T: TypedArrayElement, S: JSObjectStorage> TypedArray<T, S> {
    /// A typed array that wraps an existing object. It fails if the object is not what the type names: null,
    /// not an `ArrayBuffer` for `ArrayBuffer`, not a view for `ArrayBufferView`, not a typed array of that
    /// kind for the others, or a view over a `SharedArrayBuffer` (`buffers.rs`, rule 4).
    #[expect(clippy::result_unit_err, reason = "the signature of `mozjs`")]
    #[expect(
        clippy::not_unsafe_ptr_arg_deref,
        reason = "the signature of `mozjs`: the caller holds a live object"
    )]
    pub fn from(object: *mut JSObject) -> Result<Self, ()> {
        if object.is_null() {
            return Err(());
        }
        // SAFETY: a typed array is made from a live object that the caller holds, with a `&NoGC` or no
        // `JSContext` in use, as on SpiderMonkey, where `from` has no context either.
        let unwrapped = unsafe { T::unwrap_array(object) };
        if unwrapped.is_null() {
            return Err(());
        }
        Ok(TypedArray {
            object: S::from_raw(unwrapped),
            marker: PhantomData,
        })
    }

    /// Where the bytes are now, as elements. `None` if the buffer is detached.
    fn data(&self, mutable: bool) -> Option<NonNull<[T::Element]>> {
        // SAFETY: the object is alive while `self` is (a rooted pointer, or a `Heap`), and the callers hold a
        // `&NoGC`, or a `&mut self` that nothing else can use at the same time.
        unsafe { T::length_and_data(self.object.as_raw(), mutable) }
    }

    /// The number of elements: 0 if the buffer is detached.
    pub fn len(&self) -> usize {
        self.data(false).map_or(0, |data| data.len())
    }

    /// Whether there are no elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// # Safety
    /// The pointer to the object is for reading: changing what it points at breaks what the type says.
    pub unsafe fn underlying_object(&self) -> &S {
        &self.object
    }

    /// A copy of the elements; `None` if the buffer is detached.
    pub fn to_vec(&self) -> Option<Vec<T::Element>>
    where
        T::Element: Clone,
    {
        // SAFETY: the bytes are copied at once, and nothing runs script meanwhile.
        self.data(false)
            .map(|data| unsafe { data.as_ref() }.to_vec())
    }

    /// # Safety
    /// The slice is invalidated by a detach or a resize, which script does: it must not be used after
    /// anything that can run script. Use [`TypedArray::as_slice_safe`].
    #[deprecated = "use as_slice_safe instead"]
    pub unsafe fn as_slice(&self) -> Option<&[T::Element]> {
        // SAFETY: as for this function.
        self.data(false).map(|data| unsafe { data.as_ref() })
    }

    /// The elements, for as long as `no_gc` is borrowed: no script runs, so nothing detaches or resizes the
    /// buffer. `None` if it is detached.
    pub fn as_slice_safe<'a>(&self, _no_gc: &'a NoGC) -> Option<&'a [T::Element]> {
        // SAFETY: the block is not freed or moved while a `&NoGC` is alive (`buffers.rs`, rule 1).
        self.data(false).map(|data| unsafe { data.as_ref() })
    }

    /// # Safety
    /// As for [`TypedArray::as_slice`], and the object can be aliased by another view.
    #[deprecated = "use as_mut_slice_safe instead"]
    pub unsafe fn as_mut_slice(&mut self) -> Option<&mut [T::Element]> {
        // SAFETY: as for this function.
        self.data(true).map(|mut data| unsafe { data.as_mut() })
    }

    /// The elements, for writing, for as long as `no_gc` is borrowed. As on SpiderMonkey, another view of the
    /// same buffer can see the bytes at the same time: writing is done through one slice at a time. (The
    /// signature is `mozjs`'s, which takes a shared `&NoGC`; two arrays over one buffer could give two `&mut`
    /// to the same bytes, and a caller must not ask both.)
    #[expect(
        clippy::mut_from_ref,
        reason = "the signature of `mozjs`, which `buffer_source.rs` and the generated text use"
    )]
    pub fn as_mut_slice_safe<'a>(&mut self, _no_gc: &'a NoGC) -> Option<&'a mut [T::Element]> {
        // SAFETY: as for `as_slice_safe`.
        self.data(true).map(|mut data| unsafe { data.as_mut() })
    }

    /// Whether the buffer under the array is a `SharedArrayBuffer`. A `TypedArray` made by `from` is never over
    /// one, so this is `false` for it.
    pub fn is_shared(&self) -> bool {
        // SAFETY: as above.
        unsafe { super::buffers::jsapi::JS_GetTypedArraySharedness(self.object.as_raw()) }
    }
}

impl<T: TypedArrayElementCreator + TypedArrayElement, S: JSObjectStorage> TypedArray<T, S> {
    /// A new typed array, with the given data copied into the new buffer. The result is the object.
    ///
    /// # Safety
    /// As on SpiderMonkey: the result must be rooted before anything else can allocate.
    #[expect(clippy::result_unit_err, reason = "the signature of `mozjs`")]
    pub unsafe fn create(
        cx: &mut JSContext,
        with: CreateWith<T::Element>,
        mut result: MutableHandleObject,
    ) -> Result<(), ()> {
        let length = match with {
            CreateWith::Length(length) => length,
            CreateWith::Slice(slice) => slice.len(),
        };
        result.set(T::create_new(cx, length));
        if result.get().is_null() {
            return Err(());
        }
        if let CreateWith::Slice(data) = with {
            // SAFETY: as above.
            unsafe { Self::update_raw(data, result.get()) };
        }
        Ok(())
    }

    /// Copies `data` over the first elements of an existing typed array.
    pub fn update(&mut self, data: &[T::Element]) {
        // SAFETY: as for `as_mut_slice_safe`.
        unsafe { Self::update_raw(data, self.object.as_raw()) };
    }

    unsafe fn update_raw(data: &[T::Element], result: *mut JSObject) {
        // SAFETY: as for this function.
        let Some(mut buffer) = (unsafe { T::length_and_data(result, true) }) else {
            return;
        };
        assert!(data.len() <= buffer.len());
        // SAFETY: both ranges are in their blocks, and the blocks are two.
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), buffer.as_mut().as_mut_ptr(), data.len());
        }
    }
}

/// Which kind of typed array a `TypedArray` is, and how to find it again.
pub trait TypedArrayElement {
    /// The type of an element.
    type Element: Copy;
    /// The object itself if it is of this kind, null if it is not.
    ///
    /// # Safety
    /// `obj` must point to a live object.
    unsafe fn unwrap_array(obj: *mut JSObject) -> *mut JSObject;
    /// Where the elements are now. The `mutable` flag asks for the block for writing.
    ///
    /// # Safety
    /// `obj` must point to a live object of this kind, and the caller must hold a `&NoGC`.
    unsafe fn length_and_data(
        obj: *mut JSObject,
        mutable: bool,
    ) -> Option<NonNull<[Self::Element]>>;
}

/// The kinds that can be made: not the buffer views, which are of any kind.
pub trait TypedArrayElementCreator: TypedArrayElement {
    /// A new typed array of this kind with `length` zero elements.
    fn create_new(cx: &mut JSContext, length: usize) -> *mut JSObject;
    /// Where the elements of a typed array that was just made are.
    ///
    /// # Safety
    /// `obj` must point to a live object of this kind.
    unsafe fn get_data(obj: *mut JSObject) -> *mut Self::Element;
}

macro_rules! typed_array_element {
    (@create $t:ident, $element:ty, $kind:ident) => {
        typed_array_element!(@element $t, $element, accepts_kind(TypedArrayKind::$kind));

        impl TypedArrayElementCreator for $t {
            fn create_new(cx: &mut JSContext, length: usize) -> *mut JSObject {
                buffers::new_typed_array(cx, TypedArrayKind::$kind, length)
            }

            unsafe fn get_data(obj: *mut JSObject) -> *mut Self::Element {
                // SAFETY: as for this function.
                unsafe { Self::length_and_data(obj, true) }
                    .map_or(ptr::null_mut(), |data| data.as_ptr().cast())
            }
        }
    };
    (@element $t:ident, $element:ty, $accepts:expr) => {
        /// A kind of typed array.
        pub struct $t;

        impl TypedArrayElement for $t {
            type Element = $element;

            unsafe fn unwrap_array(obj: *mut JSObject) -> *mut JSObject {
                // SAFETY: as for this function.
                unsafe { buffers::unwrap(obj, $accepts) }
            }

            unsafe fn length_and_data(
                obj: *mut JSObject,
                mutable: bool,
            ) -> Option<NonNull<[Self::Element]>> {
                // SAFETY: as for this function.
                unsafe { buffers::elements::<$element>(obj, mutable) }
            }
        }
    };
}

typed_array_element!(@create Uint8, u8, Uint8);
typed_array_element!(@create Uint16, u16, Uint16);
typed_array_element!(@create Uint32, u32, Uint32);
typed_array_element!(@create Int8, i8, Int8);
typed_array_element!(@create Int16, i16, Int16);
typed_array_element!(@create Int32, i32, Int32);
typed_array_element!(@create Float32, f32, Float32);
typed_array_element!(@create Float64, f64, Float64);
typed_array_element!(@create ClampedU8, u8, Uint8Clamped);
typed_array_element!(@element ArrayBufferU8, u8, accepts_array_buffer);
typed_array_element!(@element ArrayBufferViewU8, u8, accepts_view);

impl TypedArrayElementCreator for ArrayBufferU8 {
    fn create_new(cx: &mut JSContext, length: usize) -> *mut JSObject {
        // SAFETY: the result is returned to a caller that roots it, as on SpiderMonkey.
        unsafe { super::buffers::wrappers2::NewArrayBuffer(cx, length) }
    }

    unsafe fn get_data(obj: *mut JSObject) -> *mut Self::Element {
        // SAFETY: as for this function.
        unsafe { Self::length_and_data(obj, true) }
            .map_or(ptr::null_mut(), |data| data.as_ptr().cast())
    }
}

macro_rules! array_alias {
    ($arr:ident, $heap_arr:ident, $elem:ty) => {
        pub type $arr = TypedArray<$elem, *mut JSObject>;
        pub type $heap_arr = TypedArray<$elem, Box<Heap<*mut JSObject>>>;
    };
}

array_alias!(Uint8ClampedArray, HeapUint8ClampedArray, ClampedU8);
array_alias!(Uint8Array, HeapUint8Array, Uint8);
array_alias!(Int8Array, HeapInt8Array, Int8);
array_alias!(Uint16Array, HeapUint16Array, Uint16);
array_alias!(Int16Array, HeapInt16Array, Int16);
array_alias!(Uint32Array, HeapUint32Array, Uint32);
array_alias!(Int32Array, HeapInt32Array, Int32);
array_alias!(Float32Array, HeapFloat32Array, Float32);
array_alias!(Float64Array, HeapFloat64Array, Float64);
array_alias!(ArrayBuffer, HeapArrayBuffer, ArrayBufferU8);
array_alias!(ArrayBufferView, HeapArrayBufferView, ArrayBufferViewU8);

impl<S: JSObjectStorage> TypedArray<ArrayBufferViewU8, S> {
    /// The type of the elements of the typed array; `MaxTypedArrayViewType` for a `DataView`.
    pub fn get_array_type(&self) -> Type {
        // SAFETY: the object is alive while `self` is.
        unsafe { super::buffers::jsapi::JS_GetArrayBufferViewType(self.object.as_raw()) }
    }
}

/// Makes a rooted typed array from an object, as `mozjs`'s macro of the name does:
/// `typedarray!(&in(cx) let array: Uint8Array = object);` gives a `Result` of a `CustomAutoRooterGuard`.
#[macro_export]
macro_rules! typedarray {
    (&in($cx:expr) $($t:tt)*) => {
        $crate::typedarray!(in(unsafe {$cx.raw_cx_no_gc()}) $($t)*);
    };
    (in($cx:expr) let $name:ident : $ty:ident = $init:expr) => {
        let mut __array =
            $crate::typedarray::$ty::from($init).map($crate::gc::CustomAutoRooter::new);

        let $name = __array.as_mut().map(|ok| ok.root($cx));
    };
    (in($cx:expr) let mut $name:ident : $ty:ident = $init:expr) => {
        let mut __array =
            $crate::typedarray::$ty::from($init).map($crate::gc::CustomAutoRooter::new);

        let mut $name = __array.as_mut().map(|ok| ok.root($cx));
    };
}
