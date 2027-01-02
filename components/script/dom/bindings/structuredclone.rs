/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! This module implements structured cloning, as defined by [HTML](https://html.spec.whatwg.org/multipage/#safe-passing-of-structured-data).

#![cfg_attr(crown, allow(crown::jscontext_first_arg))]

// SpiderMonkey's: the callbacks that its structured clone calls, with the reader and the writer that it passes in.
// Boa has a serialiser of our own (`js::structured_clone`), so everything below that is built on those is under
// `spidermonkey`, and Boa's `write` and `read` are at the end of the file.
#[cfg(feature = "spidermonkey")]
use std::ffi::CStr;
#[cfg(feature = "spidermonkey")]
use std::os::raw;
#[cfg(feature = "spidermonkey")]
use std::ptr::{self, NonNull};

use js::context::JSContext;
#[cfg(feature = "spidermonkey")]
use js::context::NoGC;
#[cfg(feature = "spidermonkey")]
use js::conversions::ToJSValConvertible;
#[cfg(feature = "spidermonkey")]
use js::glue::{
    CopyJSStructuredCloneData, GetLengthOfJSStructuredCloneData, WriteBytesToJSStructuredCloneData,
};
#[cfg(feature = "boa")]
use js::jsapi::Heap;
use js::jsapi::JSObject;
#[cfg(feature = "spidermonkey")]
use js::jsapi::{
    CloneDataPolicy, HandleObject as RawHandleObject, Heap, JS_ReadUint32Pair,
    JS_STRUCTURED_CLONE_VERSION, JS_WriteUint32PairUnchecked, JSContext as RawJSContext,
    JSStructuredCloneCallbacks, JSStructuredCloneReader, JSStructuredCloneWriter,
    MutableHandleObject as RawMutableHandleObject, StructuredCloneScope, TransferableOwnership,
};
#[cfg(feature = "spidermonkey")]
use js::jsval::UndefinedValue;
#[cfg(feature = "spidermonkey")]
use js::realm::CurrentRealm;
#[cfg(feature = "spidermonkey")]
use js::rust::JSAutoStructuredCloneBufferWrapper;
#[cfg(feature = "spidermonkey")]
use js::rust::wrappers2::{JS_ReadStructuredClone, JS_WriteStructuredClone};
use js::rust::{CustomAutoRooterGuard, HandleValue, MutableHandleValue};
#[cfg(feature = "boa")]
use js::structured_clone::{CloneError, HostObject};
use rustc_hash::FxHashMap;
use script_bindings::conversions::IDLInterface;
use script_bindings::js::JS_ClearPendingException;
#[cfg(feature = "spidermonkey")]
use script_bindings::js::JS_IsExceptionPending;
#[cfg(feature = "boa")]
use script_bindings::reflector::DomObject;
use script_bindings::serializable::Serializable;
use script_bindings::structuredclone::{
    StructuredData, StructuredDataReader, StructuredDataWriter,
};
use servo_base::id::{Index, NamespaceIndex, PipelineNamespaceId};
use servo_constellation_traits::{
    Serializable as SerializableInterface, StructuredSerializedData,
    Transferrable as TransferrableInterface,
};
use strum::IntoEnumIterator;

use crate::dom::bindings::conversions::root_from_object;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::serializable::StorageKey;
use crate::dom::bindings::transferable::Transferable;
use crate::dom::blob::Blob;
#[cfg(feature = "subtlecrypto")]
use crate::dom::cryptokey::CryptoKey;
use crate::dom::dompoint::DOMPoint;
use crate::dom::dompointreadonly::DOMPointReadOnly;
use crate::dom::file::File;
use crate::dom::filelist::FileList;
use crate::dom::globalscope::GlobalScope;
use crate::dom::imagebitmap::ImageBitmap;
use crate::dom::imagedata::ImageData;
use crate::dom::messageport::MessagePort;
use crate::dom::offscreencanvas::OffscreenCanvas;
use crate::dom::stream::readablestream::ReadableStream;
use crate::dom::stream::writablestream::WritableStream;
use crate::dom::types::{
    DOMException, DOMMatrix, DOMMatrixReadOnly, DOMQuad, DOMRect, DOMRectReadOnly,
    QuotaExceededError, TransformStream,
};
use crate::realms::enter_auto_realm;

// TODO: Should we add Min and Max const to https://github.com/servo/rust-mozjs/blob/master/src/consts.rs?
// TODO: Determine for sure which value Min and Max should have.
// NOTE: Current values found at https://dxr.mozilla.org/mozilla-central/
// rev/ff04d410e74b69acfab17ef7e73e7397602d5a68/js/public/StructuredClone.h#323
// On Boa the tag of principals is not used yet (`principals.rs` stubs its use).
#[cfg_attr(feature = "boa", allow(dead_code))]
#[repr(u32)]
pub(super) enum StructuredCloneTags {
    /// To support additional types, add new tags with values incremented from the last one before Max.
    #[expect(dead_code, reason = "a bound of the range, which no code reads")]
    Min = 0xFFFF8000,
    DomBlob = 0xFFFF8001,
    DomFile = 0xFFFF8002,
    DomFileList = 0xFFFF8003,
    MessagePort = 0xFFFF8004,
    Principals = 0xFFFF8005,
    DomPointReadOnly = 0xFFFF8006,
    DomPoint = 0xFFFF8007,
    ReadableStream = 0xFFFF8008,
    DomException = 0xFFFF8009,
    WritableStream = 0xFFFF800A,
    TransformStream = 0xFFFF800B,
    ImageBitmap = 0xFFFF800C,
    OffscreenCanvas = 0xFFFF800D,
    QuotaExceededError = 0xFFFF800E,
    DomRect = 0xFFFF800F,
    DomRectReadOnly = 0xFFFF8010,
    DomQuad = 0xFFFF8011,
    DomMatrix = 0xFFFF8012,
    DomMatrixReadOnly = 0xFFFF8013,
    ImageData = 0xFFFF8014,
    #[cfg(feature = "subtlecrypto")]
    CryptoKey = 0xFFFF8015,
    #[expect(dead_code, reason = "a bound of the range, which no code reads")]
    Max = 0xFFFFFFFF,
}

impl From<SerializableInterface> for StructuredCloneTags {
    fn from(v: SerializableInterface) -> Self {
        match v {
            SerializableInterface::File => StructuredCloneTags::DomFile,
            SerializableInterface::FileList => StructuredCloneTags::DomFileList,
            SerializableInterface::Blob => StructuredCloneTags::DomBlob,
            SerializableInterface::DomPoint => StructuredCloneTags::DomPoint,
            SerializableInterface::DomPointReadOnly => StructuredCloneTags::DomPointReadOnly,
            SerializableInterface::DomRect => StructuredCloneTags::DomRect,
            SerializableInterface::DomRectReadOnly => StructuredCloneTags::DomRectReadOnly,
            SerializableInterface::DomQuad => StructuredCloneTags::DomQuad,
            SerializableInterface::DomMatrix => StructuredCloneTags::DomMatrix,
            SerializableInterface::DomMatrixReadOnly => StructuredCloneTags::DomMatrixReadOnly,
            SerializableInterface::DomException => StructuredCloneTags::DomException,
            SerializableInterface::ImageBitmap => StructuredCloneTags::ImageBitmap,
            SerializableInterface::QuotaExceededError => StructuredCloneTags::QuotaExceededError,
            SerializableInterface::ImageData => StructuredCloneTags::ImageData,
            #[cfg(feature = "subtlecrypto")]
            SerializableInterface::CryptoKey => StructuredCloneTags::CryptoKey,
        }
    }
}

impl From<TransferrableInterface> for StructuredCloneTags {
    fn from(v: TransferrableInterface) -> Self {
        match v {
            TransferrableInterface::ImageBitmap => StructuredCloneTags::ImageBitmap,
            TransferrableInterface::MessagePort => StructuredCloneTags::MessagePort,
            TransferrableInterface::OffscreenCanvas => StructuredCloneTags::OffscreenCanvas,
            TransferrableInterface::ReadableStream => StructuredCloneTags::ReadableStream,
            TransferrableInterface::WritableStream => StructuredCloneTags::WritableStream,
            TransferrableInterface::TransformStream => StructuredCloneTags::TransformStream,
        }
    }
}

#[cfg(feature = "spidermonkey")]
fn reader_for_type(
    val: SerializableInterface,
) -> unsafe fn(
    cx: &mut JSContext,
    &GlobalScope,
    *mut JSStructuredCloneReader,
    &mut StructuredDataReader<'_>,
) -> *mut JSObject {
    match val {
        SerializableInterface::File => read_object::<File>,
        SerializableInterface::FileList => read_object::<FileList>,
        SerializableInterface::Blob => read_object::<Blob>,
        SerializableInterface::DomPoint => read_object::<DOMPoint>,
        SerializableInterface::DomPointReadOnly => read_object::<DOMPointReadOnly>,
        SerializableInterface::DomRect => read_object::<DOMRect>,
        SerializableInterface::DomRectReadOnly => read_object::<DOMRectReadOnly>,
        SerializableInterface::DomQuad => read_object::<DOMQuad>,
        SerializableInterface::DomMatrix => read_object::<DOMMatrix>,
        SerializableInterface::DomMatrixReadOnly => read_object::<DOMMatrixReadOnly>,
        SerializableInterface::DomException => read_object::<DOMException>,
        SerializableInterface::ImageBitmap => read_object::<ImageBitmap>,
        SerializableInterface::QuotaExceededError => read_object::<QuotaExceededError>,
        SerializableInterface::ImageData => read_object::<ImageData>,
        #[cfg(feature = "subtlecrypto")]
        SerializableInterface::CryptoKey => read_object::<CryptoKey>,
    }
}

#[cfg(feature = "spidermonkey")]
unsafe fn read_object<T: Serializable<crate::DomTypeHolder>>(
    cx: &mut JSContext,
    owner: &GlobalScope,
    r: *mut JSStructuredCloneReader,
    sc_reader: &mut StructuredDataReader<'_>,
) -> *mut JSObject {
    let mut name_space: u32 = 0;
    let mut index: u32 = 0;
    // It fails on data that ends too early.
    if !unsafe { JS_ReadUint32Pair(r, &mut name_space as *mut u32, &mut index as *mut u32) } {
        return ptr::null_mut();
    }
    let storage_key = StorageKey { index, name_space };

    // 1. Re-build the key for the storage location
    // of the serialized object.
    let Some(id) = storage_key.index::<T::Index>() else {
        return ptr::null_mut();
    };

    // 2. Get the transferred object from its storage, using the key.
    let objects = T::serialized_storage(StructuredData::Reader(sc_reader));
    let Some((objects_map, serialized)) = objects
        .as_mut()
        .and_then(|map| map.remove(&id).map(|serialized| (map, serialized)))
    else {
        warn!("Structured data names an object that it does not hold.");
        return ptr::null_mut();
    };
    if objects_map.is_empty() {
        *objects = None;
    }

    if let Ok(obj) = T::deserialize(cx, owner, serialized) {
        let reflector = obj.reflector().get_jsobject().get();
        sc_reader.roots.push(Heap::boxed(reflector));
        return reflector;
    }
    warn!("Reading structured data failed in {:?}.", owner.get_url());
    ptr::null_mut()
}

#[cfg(feature = "spidermonkey")]
unsafe fn write_object<T: Serializable<crate::DomTypeHolder>>(
    no_gc: &NoGC,
    interface: SerializableInterface,
    owner: &GlobalScope,
    object: &T,
    w: *mut JSStructuredCloneWriter,
    sc_writer: &mut StructuredDataWriter,
) -> bool {
    if let Ok((new_id, serialized)) = object.serialize(no_gc) {
        let objects = T::serialized_storage(StructuredData::Writer(sc_writer))
            .get_or_insert(FxHashMap::default());
        objects.insert(new_id, serialized);
        let storage_key = StorageKey::new(new_id);

        unsafe {
            assert!(JS_WriteUint32PairUnchecked(
                w,
                StructuredCloneTags::from(interface) as u32,
                0
            ));
            assert!(JS_WriteUint32PairUnchecked(
                w,
                storage_key.name_space,
                storage_key.index
            ));
        }
        return true;
    }
    warn!("Writing structured data failed in {:?}.", owner.get_url());
    false
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn read_callback(
    cx: *mut RawJSContext,
    r: *mut JSStructuredCloneReader,
    _policy: *const CloneDataPolicy,
    tag: u32,
    _data: u32,
    closure: *mut raw::c_void,
) -> *mut JSObject {
    // SAFETY: it is safe to construct a JSContext from engine hook.
    let mut cx = unsafe { JSContext::from_ptr(NonNull::new(cx).unwrap()) };
    let cx = &mut cx;

    let sc_reader = unsafe { &mut *(closure as *mut StructuredDataReader<'_>) };

    let mut realm = CurrentRealm::assert(cx);
    let global = GlobalScope::from_current_realm(&mut realm);

    for serializable in SerializableInterface::iter() {
        if tag == StructuredCloneTags::from(serializable) as u32 {
            let reader = reader_for_type(serializable);
            return unsafe { reader(cx, &global, r, sc_reader) };
        }
    }

    ptr::null_mut()
}

#[cfg(feature = "spidermonkey")]
enum OperationError {
    InterfaceDoesNotMatch,
    Exception(Error),
}

#[cfg(feature = "spidermonkey")]
unsafe fn try_serialize<T: Serializable<crate::DomTypeHolder> + IDLInterface>(
    cx: &mut JSContext,
    val: SerializableInterface,
    object: RawHandleObject,
    global: &GlobalScope,
    w: *mut JSStructuredCloneWriter,
    writer: &mut StructuredDataWriter,
) -> Result<bool, OperationError> {
    let object = unsafe { root_from_object::<T>(cx, *object) };
    if let Ok(obj) = object {
        return unsafe { Ok(write_object(cx.no_gc(), val, global, &*obj, w, writer)) };
    }
    Err(OperationError::InterfaceDoesNotMatch)
}

#[cfg(feature = "spidermonkey")]
type SerializeOperation = unsafe fn(
    &mut JSContext,
    SerializableInterface,
    RawHandleObject,
    &GlobalScope,
    *mut JSStructuredCloneWriter,
    &mut StructuredDataWriter,
) -> Result<bool, OperationError>;

#[cfg(feature = "spidermonkey")]
fn serialize_for_type(val: SerializableInterface) -> SerializeOperation {
    match val {
        SerializableInterface::File => try_serialize::<File>,
        SerializableInterface::FileList => try_serialize::<FileList>,
        SerializableInterface::Blob => try_serialize::<Blob>,
        SerializableInterface::DomPoint => try_serialize::<DOMPoint>,
        SerializableInterface::DomPointReadOnly => try_serialize::<DOMPointReadOnly>,
        SerializableInterface::DomRect => try_serialize::<DOMRect>,
        SerializableInterface::DomRectReadOnly => try_serialize::<DOMRectReadOnly>,
        SerializableInterface::DomQuad => try_serialize::<DOMQuad>,
        SerializableInterface::DomMatrix => try_serialize::<DOMMatrix>,
        SerializableInterface::DomMatrixReadOnly => try_serialize::<DOMMatrixReadOnly>,
        SerializableInterface::DomException => try_serialize::<DOMException>,
        SerializableInterface::ImageBitmap => try_serialize::<ImageBitmap>,
        SerializableInterface::QuotaExceededError => try_serialize::<QuotaExceededError>,
        SerializableInterface::ImageData => try_serialize::<ImageData>,
        #[cfg(feature = "subtlecrypto")]
        SerializableInterface::CryptoKey => try_serialize::<CryptoKey>,
    }
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn write_callback(
    cx: *mut RawJSContext,
    w: *mut JSStructuredCloneWriter,
    obj: RawHandleObject,
    _same_process_scope_required: *mut bool,
    closure: *mut raw::c_void,
) -> bool {
    // SAFETY: it is safe to construct a JSContext from engine hook.
    let mut cx = unsafe { JSContext::from_ptr(NonNull::new(cx).unwrap()) };
    let cx = &mut cx;

    let sc_writer = unsafe { &mut *(closure as *mut StructuredDataWriter) };

    let mut realm = CurrentRealm::assert(cx);
    let global = GlobalScope::from_current_realm(&mut realm);

    for serializable in SerializableInterface::iter() {
        let serializer = serialize_for_type(serializable);
        if let Ok(result) = unsafe { serializer(cx, serializable, obj, &global, w, sc_writer) } {
            return result;
        }
    }
    false
}

#[cfg(feature = "spidermonkey")]
fn receiver_for_type(
    val: TransferrableInterface,
) -> fn(
    &mut JSContext,
    &GlobalScope,
    &mut StructuredDataReader<'_>,
    u64,
    RawMutableHandleObject,
) -> Result<(), ()> {
    match val {
        TransferrableInterface::ImageBitmap => receive_object::<ImageBitmap>,
        TransferrableInterface::MessagePort => receive_object::<MessagePort>,
        TransferrableInterface::OffscreenCanvas => receive_object::<OffscreenCanvas>,
        TransferrableInterface::ReadableStream => receive_object::<ReadableStream>,
        TransferrableInterface::WritableStream => receive_object::<WritableStream>,
        TransferrableInterface::TransformStream => receive_object::<TransformStream>,
    }
}

#[cfg(feature = "spidermonkey")]
fn receive_object<T: Transferable>(
    cx: &mut JSContext,
    owner: &GlobalScope,
    sc_reader: &mut StructuredDataReader<'_>,
    extra_data: u64,
    return_object: RawMutableHandleObject,
) -> Result<(), ()> {
    // 1. Re-build the key for the storage location
    // of the transferred object.
    let big: [u8; 8] = extra_data.to_ne_bytes();
    let (name_space, index) = big.split_at(4);

    let namespace_id = PipelineNamespaceId(u32::from_ne_bytes(
        name_space
            .try_into()
            .expect("name_space to be a slice of four."),
    ));
    let id: NamespaceIndex<T::Index> = NamespaceIndex {
        namespace_id,
        index: Index::new(u32::from_ne_bytes(
            index.try_into().expect("index to be a slice of four."),
        ))
        .map_err(|_| ())?,
    };

    // 2. Get the transferred object from its storage, using the key.
    let storage = T::serialized_storage(StructuredData::Reader(sc_reader));
    let Some(objects) = storage.as_mut() else {
        return Err(());
    };
    let serialized = objects.remove(&id).ok_or(())?;
    if objects.is_empty() {
        *storage = None;
    }

    let Ok(received) = T::transfer_receive(cx, owner, id, serialized) else {
        return Err(());
    };
    return_object.set(received.reflector().rootable().get());
    sc_reader.roots.push(Heap::boxed(return_object.get()));
    Ok(())
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn read_transfer_callback(
    cx: *mut RawJSContext,
    _r: *mut JSStructuredCloneReader,
    _policy: *const CloneDataPolicy,
    tag: u32,
    _content: *mut raw::c_void,
    extra_data: u64,
    closure: *mut raw::c_void,
    return_object: RawMutableHandleObject,
) -> bool {
    let sc_reader = unsafe { &mut *(closure as *mut StructuredDataReader<'_>) };
    let mut cx = unsafe {
        // This is safe because we are in SM hook
        JSContext::from_ptr(
            NonNull::new(cx).expect("JSContext pointer should not be null in SM hook"),
        )
    };
    let mut realm = CurrentRealm::assert(&mut cx);
    let owner = GlobalScope::from_current_realm(&mut realm);

    for transferrable in TransferrableInterface::iter() {
        if tag == StructuredCloneTags::from(transferrable) as u32 {
            let transfer_receiver = receiver_for_type(transferrable);
            if transfer_receiver(&mut realm, &owner, sc_reader, extra_data, return_object).is_ok() {
                return true;
            }
        }
    }
    false
}

#[cfg(feature = "spidermonkey")]
unsafe fn try_transfer<T: Transferable + IDLInterface>(
    interface: TransferrableInterface,
    obj: RawHandleObject,
    cx: &mut JSContext,
    sc_writer: &mut StructuredDataWriter,
    tag: *mut u32,
    ownership: *mut TransferableOwnership,
    extra_data: *mut u64,
) -> Result<(), OperationError> {
    let object = unsafe { root_from_object::<T>(cx, *obj) };
    let Ok(object) = object else {
        return Err(OperationError::InterfaceDoesNotMatch);
    };

    unsafe { *tag = StructuredCloneTags::from(interface) as u32 };
    unsafe { *ownership = TransferableOwnership::SCTAG_TMO_CUSTOM };

    let (id, object) = object.transfer(cx).map_err(OperationError::Exception)?;

    // 2. Store the transferred object at a given key.
    let objects = T::serialized_storage(StructuredData::Writer(sc_writer))
        .get_or_insert(FxHashMap::default());
    objects.insert(id, object);

    let index = id.index.0.get();

    let mut big: [u8; 8] = [0; 8];
    let name_space = id.namespace_id.0.to_ne_bytes();
    let index = index.to_ne_bytes();

    let (left, right) = big.split_at_mut(4);
    left.copy_from_slice(&name_space);
    right.copy_from_slice(&index);

    // 3. Return a u64 representation of the key where the object is stored.
    unsafe { *extra_data = u64::from_ne_bytes(big) };
    Ok(())
}

#[cfg(feature = "spidermonkey")]
type TransferOperation = unsafe fn(
    TransferrableInterface,
    RawHandleObject,
    &mut JSContext,
    &mut StructuredDataWriter,
    *mut u32,
    *mut TransferableOwnership,
    *mut u64,
) -> Result<(), OperationError>;

#[cfg(feature = "spidermonkey")]
fn transfer_for_type(val: TransferrableInterface) -> TransferOperation {
    match val {
        TransferrableInterface::ImageBitmap => try_transfer::<ImageBitmap>,
        TransferrableInterface::MessagePort => try_transfer::<MessagePort>,
        TransferrableInterface::OffscreenCanvas => try_transfer::<OffscreenCanvas>,
        TransferrableInterface::ReadableStream => try_transfer::<ReadableStream>,
        TransferrableInterface::WritableStream => try_transfer::<WritableStream>,
        TransferrableInterface::TransformStream => try_transfer::<TransformStream>,
    }
}

/// <https://html.spec.whatwg.org/multipage/#structuredserializewithtransfer>
#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn write_transfer_callback(
    cx: *mut RawJSContext,
    obj: RawHandleObject,
    closure: *mut raw::c_void,
    tag: *mut u32,
    ownership: *mut TransferableOwnership,
    _content: *mut *mut raw::c_void,
    extra_data: *mut u64,
) -> bool {
    let sc_writer = unsafe { &mut *(closure as *mut StructuredDataWriter) };
    let mut cx = unsafe {
        // This is safe because we are in SM hook
        JSContext::from_ptr(
            NonNull::new(cx).expect("JSContext pointer should not be null in SM hook"),
        )
    };
    for transferable in TransferrableInterface::iter() {
        let try_transfer = transfer_for_type(transferable);

        let transfer_result = unsafe {
            try_transfer(
                transferable,
                obj,
                &mut cx,
                sc_writer,
                tag,
                ownership,
                extra_data,
            )
        };
        match transfer_result {
            Err(error) => match error {
                OperationError::InterfaceDoesNotMatch => {},
                OperationError::Exception(error) => {
                    sc_writer.error = Some(error);
                    return false;
                },
            },
            Ok(..) => return true,
        }
    }

    false
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn free_transfer_callback(
    _tag: u32,
    _ownership: TransferableOwnership,
    _content: *mut raw::c_void,
    _extra_data: u64,
    _closure: *mut raw::c_void,
) {
}

#[cfg(feature = "spidermonkey")]
unsafe fn can_transfer_for_type(
    cx: &mut JSContext,
    transferable: TransferrableInterface,
    obj: RawHandleObject,
) -> Result<bool, ()> {
    unsafe fn can_transfer<T: Transferable + IDLInterface>(
        cx: &mut JSContext,
        obj: RawHandleObject,
    ) -> Result<bool, ()> {
        unsafe { root_from_object::<T>(cx, *obj).map(|o| Transferable::can_transfer(&*o)) }
    }

    unsafe {
        match transferable {
            TransferrableInterface::ImageBitmap => can_transfer::<ImageBitmap>(cx, obj),
            TransferrableInterface::MessagePort => can_transfer::<MessagePort>(cx, obj),
            TransferrableInterface::OffscreenCanvas => can_transfer::<OffscreenCanvas>(cx, obj),
            TransferrableInterface::ReadableStream => can_transfer::<ReadableStream>(cx, obj),
            TransferrableInterface::WritableStream => can_transfer::<WritableStream>(cx, obj),
            TransferrableInterface::TransformStream => can_transfer::<TransformStream>(cx, obj),
        }
    }
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn can_transfer_callback(
    cx: *mut RawJSContext,
    obj: RawHandleObject,
    _same_process_scope_required: *mut bool,
    _closure: *mut raw::c_void,
) -> bool {
    // SAFETY: it is safe to construct a JSContext from engine hook.
    let mut cx = unsafe { JSContext::from_ptr(NonNull::new(cx).unwrap()) };
    let cx = &mut cx;

    for transferable in TransferrableInterface::iter() {
        let can_transfer = unsafe { can_transfer_for_type(cx, transferable, obj) };
        if let Ok(can_transfer) = can_transfer {
            return can_transfer;
        }
    }
    false
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn report_error_callback(
    _cx: *mut RawJSContext,
    _errorid: u32,
    closure: *mut raw::c_void,
    error_message: *const ::std::os::raw::c_char,
) {
    let msg_result = unsafe { CStr::from_ptr(error_message).to_str().map(str::to_string) };

    if let Ok(msg) = msg_result {
        let error = unsafe { &mut *(closure as *mut Option<Error>) };

        if error.is_none() {
            *error = Some(Error::DataClone(Some(msg)));
        }
    }
}

#[cfg(feature = "spidermonkey")]
unsafe extern "C" fn sab_cloned_callback(
    _cx: *mut RawJSContext,
    _receiving: bool,
    _closure: *mut ::std::os::raw::c_void,
) -> bool {
    false
}

#[cfg(feature = "spidermonkey")]
static STRUCTURED_CLONE_CALLBACKS: JSStructuredCloneCallbacks = JSStructuredCloneCallbacks {
    read: Some(read_callback),
    write: Some(write_callback),
    reportError: Some(report_error_callback),
    readTransfer: Some(read_transfer_callback),
    writeTransfer: Some(write_transfer_callback),
    freeTransfer: Some(free_transfer_callback),
    canTransfer: Some(can_transfer_callback),
    sabCloned: Some(sab_cloned_callback),
};

/// Writes a structured clone. Returns a `DataClone` error if that fails.
#[cfg(feature = "spidermonkey")]
pub(crate) fn write(
    cx: &mut JSContext,
    message: HandleValue,
    transfer: Option<CustomAutoRooterGuard<Vec<*mut JSObject>>>,
) -> Fallible<StructuredSerializedData> {
    unsafe {
        rooted!(&in(cx) let mut val = UndefinedValue());
        if let Some(transfer) = transfer {
            transfer.to_jsval(cx, val.handle_mut());
        }
        let mut sc_writer = StructuredDataWriter::default();
        let sc_writer_ptr = &mut sc_writer as *mut _;

        let scbuf = JSAutoStructuredCloneBufferWrapper::new(
            StructuredCloneScope::DifferentProcess,
            &STRUCTURED_CLONE_CALLBACKS,
        );
        let scdata = &mut ((*scbuf.as_raw_ptr()).data_);
        let policy = CloneDataPolicy {
            allowIntraClusterClonableSharedObjects_: false,
            allowSharedMemoryObjects_: false,
        };
        let result = JS_WriteStructuredClone(
            cx,
            message,
            scdata,
            StructuredCloneScope::DifferentProcess,
            &policy,
            &STRUCTURED_CLONE_CALLBACKS,
            sc_writer_ptr as *mut raw::c_void,
            val.handle(),
        );
        if !result {
            let error = if JS_IsExceptionPending(cx) {
                Error::JSFailed
            } else {
                sc_writer.error.unwrap_or(Error::DataClone(None))
            };

            return Err(error);
        }

        let nbytes = GetLengthOfJSStructuredCloneData(scdata);
        let mut data = Vec::with_capacity(nbytes);
        CopyJSStructuredCloneData(scdata, data.as_mut_ptr());
        data.set_len(nbytes);

        let data = StructuredSerializedData {
            serialized: data,
            ports: sc_writer.ports.take(),
            transform_streams: sc_writer.transform_streams_port.take(),
            points: sc_writer.points.take(),
            rects: sc_writer.rects.take(),
            quads: sc_writer.quads.take(),
            matrices: sc_writer.matrices.take(),
            exceptions: sc_writer.exceptions.take(),
            quota_exceeded_errors: sc_writer.quota_exceeded_errors.take(),
            blobs: sc_writer.blobs.take(),
            files: sc_writer.files.take(),
            file_lists: sc_writer.file_lists.take(),
            image_bitmaps: sc_writer.image_bitmaps.take(),
            transferred_image_bitmaps: sc_writer.transferred_image_bitmaps.take(),
            offscreen_canvases: sc_writer.offscreen_canvases.take(),
            image_data: sc_writer.image_data.take(),
            crypto_keys: sc_writer.crypto_keys.take(),
        };

        Ok(data)
    }
}

/// Read structured serialized data, possibly containing transferred objects.
/// Returns a vec of rooted transfer-received ports, or an error.
#[cfg(feature = "spidermonkey")]
pub(crate) fn read(
    cx: &mut JSContext,
    global: &GlobalScope,
    mut data: StructuredSerializedData,
    rval: MutableHandleValue,
) -> Fallible<Vec<DomRoot<MessagePort>>> {
    let mut realm = enter_auto_realm(cx, global);
    let cx = &mut realm.current_realm();

    rooted_vec!(let mut roots);
    let mut sc_reader = StructuredDataReader {
        error: None,
        roots,
        port_impls: data.ports.take(),
        transform_streams_port_impls: data.transform_streams.take(),
        blob_impls: data.blobs.take(),
        files: data.files.take(),
        file_lists: data.file_lists.take(),
        points: data.points.take(),
        rects: data.rects.take(),
        quads: data.quads.take(),
        matrices: data.matrices.take(),
        exceptions: data.exceptions.take(),
        quota_exceeded_errors: data.quota_exceeded_errors.take(),
        image_bitmaps: data.image_bitmaps.take(),
        transferred_image_bitmaps: data.transferred_image_bitmaps.take(),
        offscreen_canvases: data.offscreen_canvases.take(),
        image_data: data.image_data.take(),
        crypto_keys: data.crypto_keys.take(),
    };
    let sc_reader_ptr = &mut sc_reader as *mut _;
    unsafe {
        let scbuf = JSAutoStructuredCloneBufferWrapper::new(
            StructuredCloneScope::DifferentProcess,
            &STRUCTURED_CLONE_CALLBACKS,
        );
        let scdata = &mut ((*scbuf.as_raw_ptr()).data_);

        WriteBytesToJSStructuredCloneData(
            data.serialized.as_mut_ptr() as *const u8,
            data.serialized.len(),
            scdata,
        );

        let result = JS_ReadStructuredClone(
            cx,
            scdata,
            JS_STRUCTURED_CLONE_VERSION,
            StructuredCloneScope::DifferentProcess,
            rval,
            &CloneDataPolicy {
                allowIntraClusterClonableSharedObjects_: false,
                allowSharedMemoryObjects_: false,
            },
            &STRUCTURED_CLONE_CALLBACKS,
            sc_reader_ptr as *mut raw::c_void,
        );
        if !result {
            let error = if JS_IsExceptionPending(cx) {
                Error::JSFailed
            } else {
                sc_reader.error.unwrap_or(Error::DataClone(None))
            };

            return Err(error);
        }

        let mut message_ports = vec![];
        for reflector in sc_reader.roots.iter() {
            let Ok(message_port) = root_from_object::<MessagePort>(cx, reflector.get()) else {
                continue;
            };
            message_ports.push(message_port);
        }
        // Any transfer-received port-impls should have been taken out.
        if sc_reader.port_impls.is_some() {
            return Err(Error::DataClone(Some(
                "Not every transferred port was received".into(),
            )));
        }
        Ok(message_ports)
    }
}

/// [`read`] for a caller that has no script to throw to, and answers a failure itself (with a
/// `messageerror` event, say). The engine's exception is discarded: it would otherwise meet
/// whatever runs next on the thread.
pub(crate) fn read_or_clear(
    cx: &mut JSContext,
    global: &GlobalScope,
    data: StructuredSerializedData,
    rval: MutableHandleValue,
) -> Result<Vec<DomRoot<MessagePort>>, ()> {
    read(cx, global, data, rval).map_err(|_| JS_ClearPendingException(cx))
}

/// Runs `$body` with `$T` as the type of the transferable interface `$interface`.
#[cfg(feature = "boa")]
macro_rules! with_transferable {
    ($interface:expr, $T:ident => $body:expr) => {
        match $interface {
            TransferrableInterface::ImageBitmap => {
                type $T = ImageBitmap;
                $body
            },
            TransferrableInterface::MessagePort => {
                type $T = MessagePort;
                $body
            },
            TransferrableInterface::OffscreenCanvas => {
                type $T = OffscreenCanvas;
                $body
            },
            TransferrableInterface::ReadableStream => {
                type $T = ReadableStream;
                $body
            },
            TransferrableInterface::WritableStream => {
                type $T = WritableStream;
                $body
            },
            TransferrableInterface::TransformStream => {
                type $T = TransformStream;
                $body
            },
        }
    };
}

/// The platform objects of a message that Boa writes.
#[cfg(feature = "boa")]
#[derive(Default)]
struct BoaWriter {
    data: StructuredDataWriter,
}

#[cfg(feature = "boa")]
// SAFETY: `read` and `receive` never return a pointer.
unsafe impl js::structured_clone::Host for BoaWriter {
    fn write(
        &mut self,
        cx: &mut JSContext,
        object: *mut JSObject,
    ) -> Option<Result<HostObject, CloneError>> {
        SerializableInterface::iter().find_map(|interface| {
            let (serialize, _) = functions_for_type(interface);
            let key = serialize(cx, object, &mut self.data)?;
            Some(
                key.map(|key| HostObject {
                    interface: StructuredCloneTags::from(interface) as u32,
                    name_space: key.name_space,
                    index: key.index,
                })
                .ok_or(CloneError::DataClone("the object cannot be cloned")),
            )
        })
    }

    fn read(
        &mut self,
        _cx: &mut JSContext,
        _object: HostObject,
    ) -> Result<*mut JSObject, CloneError> {
        Err(CloneError::DataClone("the data cannot be read"))
    }

    fn transferable(&mut self, cx: &mut JSContext, object: *mut JSObject) -> bool {
        TransferrableInterface::iter().any(|interface| {
            // SAFETY: the serialiser keeps the object alive.
            with_transferable!(interface, T => unsafe { root_from_object::<T>(cx, object) }.is_ok())
        })
    }

    /// <https://html.spec.whatwg.org/multipage/#structuredserializewithtransfer>
    fn transfer(
        &mut self,
        cx: &mut JSContext,
        object: *mut JSObject,
    ) -> Result<HostObject, CloneError> {
        const REFUSED: CloneError = CloneError::DataClone("the object cannot be transferred");
        for interface in TransferrableInterface::iter() {
            let written = with_transferable!(interface, T => {
                // SAFETY: the serialiser keeps the object alive.
                let Ok(object) = (unsafe { root_from_object::<T>(cx, object) }) else {
                    continue;
                };
                if !Transferable::can_transfer(&*object) {
                    return Err(REFUSED);
                }
                match object.transfer(cx) {
                    Ok((id, data)) => {
                        <T as Transferable>::serialized_storage(StructuredData::Writer(&mut self.data))
                            .get_or_insert_default()
                            .insert(id, data);
                        HostObject {
                            interface: StructuredCloneTags::from(interface) as u32,
                            name_space: id.namespace_id.0,
                            index: id.index.0.get(),
                        }
                    },
                    Err(error) => {
                        self.data.error = Some(error);
                        return Err(REFUSED);
                    },
                }
            });
            return Ok(written);
        }
        Err(REFUSED)
    }
}

/// The platform objects of a message that Boa reads.
#[cfg(feature = "boa")]
struct BoaReader<'a, 'b> {
    global: &'a GlobalScope,
    data: &'a mut StructuredDataReader<'b>,
    /// The ports that were received.
    ports: Vec<DomRoot<MessagePort>>,
}

#[cfg(feature = "boa")]
// SAFETY: what `read` returns is the reflector of an object that `deserialize_as` has put into the reader's `roots`,
// which live until after the read of the bytes. What `receive` returns is the reflector of the object that it has
// just made and rooted, and nothing after the drop of that root allocates on the script heap.
unsafe impl js::structured_clone::Host for BoaReader<'_, '_> {
    fn write(
        &mut self,
        _cx: &mut JSContext,
        _object: *mut JSObject,
    ) -> Option<Result<HostObject, CloneError>> {
        None
    }

    fn read(
        &mut self,
        cx: &mut JSContext,
        object: HostObject,
    ) -> Result<*mut JSObject, CloneError> {
        SerializableInterface::iter()
            .find(|interface| StructuredCloneTags::from(*interface) as u32 == object.interface)
            .and_then(|interface| {
                let (_, deserialize) = functions_for_type(interface);
                let key = StorageKey {
                    name_space: object.name_space,
                    index: object.index,
                };
                deserialize(cx, self.global, key, self.data)
            })
            .ok_or(CloneError::DataClone("the data cannot be read"))
    }

    /// <https://html.spec.whatwg.org/multipage/#structureddeserializewithtransfer>
    fn receive(
        &mut self,
        cx: &mut JSContext,
        object: HostObject,
    ) -> Result<*mut JSObject, CloneError> {
        const WRONG: CloneError = CloneError::DataClone("a transferred object cannot be received");
        let interface = TransferrableInterface::iter()
            .find(|interface| StructuredCloneTags::from(*interface) as u32 == object.interface)
            .ok_or(WRONG)?;
        let namespace_id = PipelineNamespaceId(object.name_space);
        let received = with_transferable!(interface, T => {
            let id: NamespaceIndex<<T as Transferable>::Index> =
                NamespaceIndex { namespace_id, index: Index::new(object.index).map_err(|_| WRONG)? };
            let data = <T as Transferable>::serialized_storage(StructuredData::Reader(&mut *self.data))
                .as_mut()
                .and_then(|storage| storage.remove(&id))
                .ok_or(WRONG)?;
            let received = T::transfer_receive(cx, self.global, id, data).map_err(|_| WRONG)?;
            received.reflector().get_jsobject().get()
        });
        if matches!(interface, TransferrableInterface::MessagePort) {
            // SAFETY: it has just been made.
            let port = unsafe { root_from_object::<MessagePort>(cx, received) };
            self.ports.push(port.map_err(|_| WRONG)?);
        }
        Ok(received)
    }
}

#[cfg_attr(not(feature = "spidermonkey"), allow(clippy::needless_update))]
/// Writes a structured clone. Returns a `DataClone` error if that fails.
///
/// On Boa the bytes are those of `js::structured_clone` (4.4 of the plan), with the platform objects in the same
/// tables as on SpiderMonkey.
#[cfg(feature = "boa")]
pub(crate) fn write(
    cx: &mut JSContext,
    message: HandleValue,
    transfer: Option<CustomAutoRooterGuard<Vec<*mut JSObject>>>,
) -> Fallible<StructuredSerializedData> {
    let transfer: &[*mut JSObject] = match transfer {
        Some(ref transfer) => transfer,
        None => &[],
    };
    let mut host = BoaWriter::default();
    let serialized =
        match js::structured_clone::write_with_transfer(cx, message, transfer, &mut host) {
            Ok(serialized) => serialized,
            Err(error) => return Err(host.data.error.take().unwrap_or_else(|| boa_error(error))),
        };
    let written = host.data;
    Ok(StructuredSerializedData {
        serialized,
        ports: written.ports,
        transform_streams: written.transform_streams_port,
        transferred_image_bitmaps: written.transferred_image_bitmaps,
        offscreen_canvases: written.offscreen_canvases,
        points: written.points,
        rects: written.rects,
        quads: written.quads,
        matrices: written.matrices,
        exceptions: written.exceptions,
        quota_exceeded_errors: written.quota_exceeded_errors,
        blobs: written.blobs,
        files: written.files,
        file_lists: written.file_lists,
        image_bitmaps: written.image_bitmaps,
        image_data: written.image_data,
        crypto_keys: written.crypto_keys,
        ..Default::default()
    })
}

/// Read structured serialized data, possibly containing transferred objects.
/// Returns a vec of rooted transfer-received ports, or an error.
///
/// On Boa a message that carries a transferred object that the bytes do not name is refused.
#[cfg(feature = "boa")]
pub(crate) fn read(
    cx: &mut JSContext,
    global: &GlobalScope,
    data: StructuredSerializedData,
    rval: MutableHandleValue,
) -> Fallible<Vec<DomRoot<MessagePort>>> {
    let mut realm = enter_auto_realm(cx, global);
    read_in_current_realm(&mut realm, global, data, rval)
}

/// [`read`] into the realm that is running, which may be an isolated world of `global`: what is made is of that world.
/// Nothing may have been transferred then, because a transferred object is given as the page's wrapper.
#[cfg(feature = "boa")]
pub(crate) fn read_in_current_realm(
    cx: &mut JSContext,
    global: &GlobalScope,
    data: StructuredSerializedData,
    rval: MutableHandleValue,
) -> Fallible<Vec<DomRoot<MessagePort>>> {
    // Every field by name, so that a new one is not forgotten here.
    let StructuredSerializedData {
        serialized,
        blobs,
        files,
        file_lists,
        points,
        rects,
        quads,
        matrices,
        exceptions,
        quota_exceeded_errors,
        ports,
        transform_streams,
        image_bitmaps,
        transferred_image_bitmaps,
        offscreen_canvases,
        image_data,
        crypto_keys,
    } = data;
    fn carries<K, V>(table: &Option<FxHashMap<K, V>>) -> bool {
        table.as_ref().is_some_and(|table| !table.is_empty())
    }

    rooted_vec!(let mut roots);
    let mut sc_reader = StructuredDataReader {
        error: None,
        roots,
        port_impls: ports,
        transform_streams_port_impls: transform_streams,
        blob_impls: blobs,
        files,
        file_lists,
        points,
        rects,
        quads,
        matrices,
        exceptions,
        quota_exceeded_errors,
        image_bitmaps,
        transferred_image_bitmaps,
        offscreen_canvases,
        image_data,
        crypto_keys,
    };
    let mut host = BoaReader {
        global,
        data: &mut sc_reader,
        ports: vec![],
    };
    js::structured_clone::read(cx, &serialized, &mut host, rval).map_err(boa_error)?;
    let received = host.ports;
    // Every transferred object should have been taken out.
    if carries(&sc_reader.port_impls) ||
        carries(&sc_reader.transform_streams_port_impls) ||
        carries(&sc_reader.transferred_image_bitmaps) ||
        carries(&sc_reader.offscreen_canvases)
    {
        return Err(Error::DataClone(Some(
            "the message carries an object that cannot be read".to_owned(),
        )));
    }
    Ok(received)
}

/// `None` if the object is not of the interface; `Some(None)` if it is and cannot be serialized.
#[cfg(feature = "boa")]
type SerializeFunction =
    fn(&mut JSContext, *mut JSObject, &mut StructuredDataWriter) -> Option<Option<StorageKey>>;

#[cfg(feature = "boa")]
type DeserializeFunction = fn(
    &mut JSContext,
    &GlobalScope,
    StorageKey,
    &mut StructuredDataReader<'_>,
) -> Option<*mut JSObject>;

#[cfg(feature = "boa")]
fn functions_for_type(val: SerializableInterface) -> (SerializeFunction, DeserializeFunction) {
    fn of<T>() -> (SerializeFunction, DeserializeFunction)
    where
        T: Serializable<crate::DomTypeHolder> + IDLInterface + js::dom::DomObject,
    {
        (serialize_as::<T>, deserialize_as::<T>)
    }
    match val {
        SerializableInterface::File => of::<File>(),
        SerializableInterface::FileList => of::<FileList>(),
        SerializableInterface::Blob => of::<Blob>(),
        SerializableInterface::DomPoint => of::<DOMPoint>(),
        SerializableInterface::DomPointReadOnly => of::<DOMPointReadOnly>(),
        SerializableInterface::DomRect => of::<DOMRect>(),
        SerializableInterface::DomRectReadOnly => of::<DOMRectReadOnly>(),
        SerializableInterface::DomQuad => of::<DOMQuad>(),
        SerializableInterface::DomMatrix => of::<DOMMatrix>(),
        SerializableInterface::DomMatrixReadOnly => of::<DOMMatrixReadOnly>(),
        SerializableInterface::DomException => of::<DOMException>(),
        SerializableInterface::ImageBitmap => of::<ImageBitmap>(),
        SerializableInterface::QuotaExceededError => of::<QuotaExceededError>(),
        SerializableInterface::ImageData => of::<ImageData>(),
        #[cfg(feature = "subtlecrypto")]
        SerializableInterface::CryptoKey => of::<CryptoKey>(),
    }
}

#[cfg(feature = "boa")]
#[expect(unsafe_code)]
fn serialize_as<T>(
    cx: &mut JSContext,
    object: *mut JSObject,
    writer: &mut StructuredDataWriter,
) -> Option<Option<StorageKey>>
where
    T: Serializable<crate::DomTypeHolder> + IDLInterface + js::dom::DomObject,
{
    // SAFETY: the serialiser keeps the object alive while it asks.
    let object = unsafe { root_from_object::<T>(cx, object) }.ok()?;
    let Ok((id, serialized)) = object.serialize(cx.no_gc()) else {
        return Some(None);
    };
    T::serialized_storage(StructuredData::Writer(writer))
        .get_or_insert_default()
        .insert(id, serialized);
    Some(Some(StorageKey::new(id)))
}

#[cfg(feature = "boa")]
fn deserialize_as<T>(
    cx: &mut JSContext,
    owner: &GlobalScope,
    key: StorageKey,
    reader: &mut StructuredDataReader<'_>,
) -> Option<*mut JSObject>
where
    T: Serializable<crate::DomTypeHolder> + IDLInterface + js::dom::DomObject,
{
    let id = key.index::<T::Index>()?;
    let serialized = T::serialized_storage(StructuredData::Reader(reader))
        .as_mut()?
        .remove(&id)?;
    let object = T::deserialize(cx, owner, serialized).ok()?;
    // The wrapper of the world that reads, which is not always the page's (`read_in_current_realm`).
    let reflector = js::dom::wrap(&*object, cx);
    reader.roots.push(Heap::boxed(reflector));
    Some(reflector)
}

#[cfg(feature = "boa")]
fn boa_error(error: js::structured_clone::CloneError) -> Error {
    match error {
        js::structured_clone::CloneError::DataClone(message) => {
            Error::DataClone(Some(message.to_owned()))
        },
        js::structured_clone::CloneError::Thrown => Error::JSFailed,
    }
}
