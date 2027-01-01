/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::any::Any;
use std::cell::Cell;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

use ipc_channel::ipc::IpcSharedMemory;
use malloc_size_of::MallocSizeOf;
use serde::de::VariantAccess;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::generic_channel::{answers, use_ipc};

/// The second field is what lives as long as the memory does: see [`GenericSharedMemory::hold`].
/// It stands last, so that it is dropped after the region is closed.
#[derive(Clone)]
pub struct GenericSharedMemory(GenericSharedMemoryVariant, Option<Held>);

type Held = Arc<dyn Any + Send + Sync>;

enum GenericSharedMemoryVariant {
    Ipc(IpcSharedMemory),
    InProcess(Arc<Vec<u8>>),
    /// With more than one process, the bytes of a region that could not be made or copied (at
    /// the limit on open descriptors). They are read here as any other. The first send that can
    /// make the region makes it, and every later send of this value or a clone copies that one.
    NoRegion(Arc<Fallback>),
}

/// See [`GenericSharedMemoryVariant::NoRegion`].
struct Fallback {
    /// Kept also once the region is made: a reader may still borrow them.
    bytes: Arc<Vec<u8>>,
    /// What is read and sent from the moment it is there.
    region: OnceLock<IpcSharedMemory>,
}

impl Fallback {
    fn new(bytes: Arc<Vec<u8>>) -> Arc<Self> {
        Arc::new(Fallback {
            bytes,
            region: OnceLock::new(),
        })
    }

    fn bytes(&self) -> &[u8] {
        match self.region.get() {
            Some(region) => region,
            None => self.bytes.as_slice(),
        }
    }

    /// The one region of these bytes, made now if there is none yet.
    fn region(&self) -> std::io::Result<&IpcSharedMemory> {
        if let Some(region) = self.region.get() {
            return Ok(region);
        }
        let made = IpcSharedMemory::try_from_bytes(&self.bytes)?;
        // Another thread may have been first: its region is the one, and this one is closed.
        Ok(self.region.get_or_init(|| made))
    }
}

impl Clone for GenericSharedMemoryVariant {
    fn clone(&self) -> Self {
        match self {
            Self::Ipc(memory) => match memory.try_clone() {
                Ok(copy) => Self::Ipc(copy),
                Err(error) => no_region(&error, copy_of(memory)),
            },
            Self::InProcess(bytes) => Self::InProcess(bytes.clone()),
            Self::NoRegion(fallback) => Self::NoRegion(fallback.clone()),
        }
    }
}

thread_local! {
    /// Set when a message of this thread was not written because a region in it could not be
    /// made or copied.
    static REGION_NOT_MADE: Cell<bool> = const { Cell::new(false) };
}

/// Whether a send of this thread has failed for a region that could not be made, since this was
/// last asked. The channel is as it was then: nothing of the message was written.
pub fn take_region_not_made() -> bool {
    REGION_NOT_MADE.with(|flag| flag.replace(false))
}

/// The bytes on the heap, which needs no descriptor. Without the memory for them the thread
/// panics, as it did when there was none for the region; an allocation that fails by itself
/// would end the process, and a page chooses some of the lengths.
fn copy_of(bytes: &[u8]) -> Vec<u8> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .expect("memory for shared bytes");
    copy.extend_from_slice(bytes);
    copy
}

fn no_region(error: &std::io::Error, bytes: Vec<u8>) -> GenericSharedMemoryVariant {
    log::warn!(
        "No shared memory for {} bytes: {error}. They stay in this process.",
        bytes.len()
    );
    GenericSharedMemoryVariant::NoRegion(Fallback::new(Arc::new(bytes)))
}

impl AsRef<[u8]> for GenericSharedMemory {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl Deref for GenericSharedMemory {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        match &self.0 {
            GenericSharedMemoryVariant::Ipc(ipc_shared_memory) => ipc_shared_memory,
            GenericSharedMemoryVariant::InProcess(items) => items.as_slice(),
            GenericSharedMemoryVariant::NoRegion(fallback) => fallback.bytes(),
        }
    }
}

impl MallocSizeOf for GenericSharedMemory {
    fn size_of(&self, ops: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        match &self.0 {
            GenericSharedMemoryVariant::Ipc(_) => 0,
            GenericSharedMemoryVariant::InProcess(items) => items.size_of(ops),
            GenericSharedMemoryVariant::NoRegion(fallback) => fallback.bytes.size_of(ops),
        }
    }
}

impl GenericSharedMemory {
    /// None of the constructors panics when a region cannot be made:
    /// its bytes stay in this process.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let variant = if use_ipc() {
            match IpcSharedMemory::try_from_bytes(bytes) {
                Ok(memory) => GenericSharedMemoryVariant::Ipc(memory),
                Err(error) => no_region(&error, copy_of(bytes)),
            }
        } else {
            GenericSharedMemoryVariant::InProcess(Arc::new(bytes.to_owned()))
        };
        GenericSharedMemory(variant, None)
    }

    pub fn from_byte(data: u8, length: usize) -> Self {
        let filled = || {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(length)
                .expect("memory for shared bytes");
            bytes.resize(length, data);
            bytes
        };
        let variant = if use_ipc() {
            match IpcSharedMemory::try_from_byte(data, length) {
                Ok(memory) => GenericSharedMemoryVariant::Ipc(memory),
                Err(error) => no_region(&error, filled()),
            }
        } else {
            GenericSharedMemoryVariant::InProcess(Arc::new(vec![data; length]))
        };
        GenericSharedMemory(variant, None)
    }

    /// Build a `GenericSharedMemory` from a `Vec<u8>`.
    ///
    /// In single-process mode this allows reusing the Vec and the only cost is
    /// allocating a new Arc. Prefer over `Self::from_bytes` if ownership is
    /// transferred.
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        let variant = if use_ipc() {
            match IpcSharedMemory::try_from_bytes(&bytes) {
                Ok(memory) => GenericSharedMemoryVariant::Ipc(memory),
                Err(error) => no_region(&error, bytes),
            }
        } else {
            GenericSharedMemoryVariant::InProcess(Arc::new(bytes))
        };
        GenericSharedMemory(variant, None)
    }

    /// Build a `GenericSharedMemory` from an `Arc<Vec<u8>>`.
    ///
    /// In single-process mode this allows creating shared memory without copying.
    pub fn from_arc_vec(arc: Arc<Vec<u8>>) -> Self {
        let variant = if use_ipc() {
            match IpcSharedMemory::try_from_bytes(&arc) {
                Ok(memory) => GenericSharedMemoryVariant::Ipc(memory),
                Err(error) => {
                    log::warn!(
                        "No shared memory for {} bytes: {error}. They stay in this process.",
                        arc.len()
                    );
                    GenericSharedMemoryVariant::NoRegion(Fallback::new(arc))
                },
            }
        } else {
            GenericSharedMemoryVariant::InProcess(arc)
        };
        GenericSharedMemory(variant, None)
    }

    /// Free operation in single process mode.
    /// If multiple `GenericSharedmemory` point to the same value this is safe to use and only effects the value currently hold.
    pub fn into_arc_vec(self) -> Arc<Vec<u8>> {
        match self.0 {
            GenericSharedMemoryVariant::Ipc(ipc_shared_memory) => {
                Arc::new(ipc_shared_memory.to_vec())
            },
            GenericSharedMemoryVariant::InProcess(arc) => arc,
            GenericSharedMemoryVariant::NoRegion(fallback) => match fallback.region.get() {
                Some(region) => Arc::new(region.to_vec()),
                None => fallback.bytes.clone(),
            },
        }
    }

    /// Keep `guard` for as long as this value or a clone of it lives: the first process counts
    /// the descriptor of a region that a content process sent until the region is dropped.
    pub fn hold(&mut self, guard: Arc<dyn Any + Send + Sync>) {
        self.1 = Some(guard);
    }

    pub fn from_bytes_with_mutator(bytes: &[u8], mutator: impl FnOnce(&mut [u8])) -> Self {
        let mut shared_memory = Self::from_bytes(bytes);
        match &mut shared_memory.0 {
            GenericSharedMemoryVariant::Ipc(ipc_shared_memory) => {
                #[expect(unsafe_code)]
                unsafe {
                    mutator(ipc_shared_memory.deref_mut())
                }
            },
            GenericSharedMemoryVariant::InProcess(arc) => mutator(
                Arc::get_mut(arc)
                    .expect("Arc just created from bytes")
                    .as_mut_slice(),
            ),
            GenericSharedMemoryVariant::NoRegion(fallback) => mutator(
                Arc::get_mut(fallback)
                    .and_then(|fallback| Arc::get_mut(&mut fallback.bytes))
                    .expect("Arc just created from bytes")
                    .as_mut_slice(),
            ),
        }
        shared_memory
    }

    #[expect(unsafe_code)]
    /// Returns a mutable reference to the deref of this IpcSharedMemory.
    ///
    /// # Safety
    ///
    /// This is safe if there is only one reader/writer on the data. In single process mode breaking invariant causes panics.
    pub unsafe fn deref_mut(&mut self) -> &mut [u8] {
        match &mut self.0 {
            GenericSharedMemoryVariant::Ipc(ipc_shared_memory) => {
                #[expect(unsafe_code)]
                unsafe {
                    ipc_shared_memory.deref_mut()
                }
            },
            GenericSharedMemoryVariant::InProcess(arc) => Arc::get_mut(arc)
                .expect("Arc just created from bytes")
                .as_mut_slice(),
            GenericSharedMemoryVariant::NoRegion(fallback) => {
                // A copy of a region shares its memory and may be written; here it gets its
                // own.
                if Arc::get_mut(fallback).is_none() {
                    *fallback = Fallback::new(Arc::new(copy_of(fallback.bytes())));
                }
                let fallback = Arc::get_mut(fallback).expect("it is this value's own");
                match fallback.region.get_mut() {
                    Some(region) => {
                        #[expect(unsafe_code)]
                        unsafe {
                            region.deref_mut()
                        }
                    },
                    None => Arc::make_mut(&mut fallback.bytes).as_mut_slice(),
                }
            },
        }
    }
}

impl fmt::Debug for GenericSharedMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GenericSharedMemory").finish()
    }
}

impl Serialize for GenericSharedMemory {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            GenericSharedMemoryVariant::Ipc(memory) => {
                // A measure of an answer counts the region by its length (see `answer_size`).
                answers::note_region(memory.len());
                if answers::measuring() {
                    // Serializing a region copies it (a new descriptor and a new mapping), which
                    // fails without descriptors left. A measure serializes the place of the
                    // region (an index, as in the message) and leaves the region alone.
                    return s.serialize_newtype_variant("GenericSharedMemory", 0, "Ipc", &0usize);
                }
                s.serialize_newtype_variant("GenericSharedMemory", 0, "Ipc", memory)
                    .inspect_err(|_| not_sent(memory.len()))
            },
            GenericSharedMemoryVariant::NoRegion(fallback) => {
                let length = fallback.bytes.len();
                answers::note_region(length);
                if answers::measuring() {
                    return s.serialize_newtype_variant("GenericSharedMemory", 0, "Ipc", &0usize);
                }
                let memory = fallback.region().map_err(|error| {
                    not_sent(length);
                    serde::ser::Error::custom(error)
                })?;
                s.serialize_newtype_variant("GenericSharedMemory", 0, "Ipc", memory)
                    .inspect_err(|_| not_sent(memory.len()))
            },
            GenericSharedMemoryVariant::InProcess(arc) => {
                if use_ipc() {
                    return Err(serde::ser::Error::custom(
                        "Arc<Vec<u8>> found in multiprocess mode!",
                    ));
                }
                // The bytes themselves, so that what is serialized can be kept and read any
                // number of times.
                // As one byte string, which is copied whole and not byte by byte.
                let bytes = serde_bytes::Bytes::new(arc);
                s.serialize_newtype_variant("GenericSharedMemory", 1, "InProcess", bytes)
            },
        }
    }
}

fn not_sent(length: usize) {
    REGION_NOT_MADE.with(|flag| flag.set(true));
    log::warn!("A message is not sent: no shared memory for {length} bytes of it.");
}

struct GenericSharedMemoryVisitor {}

impl<'de> serde::de::Visitor<'de> for GenericSharedMemoryVisitor {
    type Value = GenericSharedMemory;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a GenericReceiver variant")
    }

    fn visit_enum<A>(self, data: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::EnumAccess<'de>,
    {
        #[derive(Deserialize)]
        enum GenericSharedMemoryVariantNames {
            Ipc,
            InProcess,
        }

        let (variant_name, variant_data): (GenericSharedMemoryVariantNames, _) = data.variant()?;

        match variant_name {
            GenericSharedMemoryVariantNames::Ipc => variant_data
                .newtype_variant::<IpcSharedMemory>()
                .map(|receiver| {
                    GenericSharedMemory(GenericSharedMemoryVariant::Ipc(receiver), None)
                }),
            GenericSharedMemoryVariantNames::InProcess => {
                if use_ipc() {
                    return Err(serde::de::Error::custom(
                        "Arc data found in multiprocess mode!",
                    ));
                }
                variant_data
                    .newtype_variant::<serde_bytes::ByteBuf>()
                    .map(|bytes| {
                        let bytes = Arc::new(bytes.into_vec());
                        GenericSharedMemory(GenericSharedMemoryVariant::InProcess(bytes), None)
                    })
            },
        }
    }
}

impl<'a> Deserialize<'a> for GenericSharedMemory {
    fn deserialize<D>(d: D) -> Result<GenericSharedMemory, D::Error>
    where
        D: Deserializer<'a>,
    {
        d.deserialize_enum(
            "GenericSharedMemory",
            &["Ipc", "InProcess"],
            GenericSharedMemoryVisitor {},
        )
    }
}

#[cfg(test)]
mod single_process_shared_memory_test {
    use std::sync::Arc;

    use ipc_channel::ipc::IpcSharedMemory;

    use super::GenericSharedMemory;
    use crate::generic_channel::{self};

    #[test]
    fn test_ipc() {
        let bytes = vec![0xba; 10];
        let bytes_copy = bytes.clone();
        let shared_memory = GenericSharedMemory(
            super::GenericSharedMemoryVariant::Ipc(IpcSharedMemory::from_bytes(&bytes)),
            None,
        );

        let (send, recv) = generic_channel::channel().unwrap();
        send.send(shared_memory).expect("Could not send");
        assert_eq!(recv.recv().unwrap().to_vec(), bytes_copy);
    }

    #[test]
    fn test_inprocess_serialized_form_holds_the_bytes() {
        let bytes = vec![0xba; 10];
        let shared_memory = GenericSharedMemory(
            super::GenericSharedMemoryVariant::InProcess(Arc::new(bytes.clone())),
            None,
        );
        let serialized = postcard::to_stdvec(&shared_memory).expect("Could not serialize");
        drop(shared_memory);

        assert!(serialized.ends_with(&bytes), "{serialized:?}");
        for _ in 0..2 {
            let read: GenericSharedMemory =
                postcard::from_bytes(&serialized).expect("Could not deserialize");
            assert_eq!(read.to_vec(), bytes);
        }
    }

    #[test]
    fn test_inprocess_serialized_form_is_one_byte_string() {
        // Long enough for a length of more than one byte.
        let bytes: Vec<u8> = (0..=255).cycle().take(300).collect();
        let shared_memory = GenericSharedMemory(
            super::GenericSharedMemoryVariant::InProcess(Arc::new(bytes.clone())),
            None,
        );
        let serialized = postcard::to_stdvec(&shared_memory).expect("Could not serialize");

        // The variant and then the bytes.
        let as_byte_string = postcard::to_stdvec(&(1u8, serde_bytes::Bytes::new(&bytes)))
            .expect("Could not serialize");
        assert_eq!(serialized, as_byte_string);

        // What was stored as a sequence of bytes reads back.
        let as_sequence =
            postcard::to_stdvec(&(1u8, bytes.as_slice())).expect("Could not serialize");
        let read: GenericSharedMemory =
            postcard::from_bytes(&as_sequence).expect("Could not deserialize");
        assert_eq!(read.to_vec(), bytes);
    }

    #[test]
    fn test_inprocess() {
        let bytes = vec![0xba; 10];
        let bytes_copy = bytes.clone();
        let shared_memory = GenericSharedMemory(
            super::GenericSharedMemoryVariant::InProcess(Arc::new(bytes.clone())),
            None,
        );

        let (send, recv) = generic_channel::channel().unwrap();
        send.send(shared_memory).expect("Could not send");
        assert_eq!(recv.recv().unwrap().to_vec(), bytes_copy);
    }
}
