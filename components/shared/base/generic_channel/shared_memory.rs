/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::any::Any;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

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

#[derive(Clone)]
enum GenericSharedMemoryVariant {
    Ipc(IpcSharedMemory),
    InProcess(Arc<Vec<u8>>),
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
        }
    }
}

impl MallocSizeOf for GenericSharedMemory {
    fn size_of(&self, ops: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        match &self.0 {
            GenericSharedMemoryVariant::Ipc(_) => 0,
            GenericSharedMemoryVariant::InProcess(items) => items.size_of(ops),
        }
    }
}

impl GenericSharedMemory {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        if use_ipc() {
            GenericSharedMemory(
                GenericSharedMemoryVariant::Ipc(IpcSharedMemory::from_bytes(bytes)),
                None,
            )
        } else {
            GenericSharedMemory(
                GenericSharedMemoryVariant::InProcess(Arc::new(bytes.to_owned())),
                None,
            )
        }
    }

    pub fn from_byte(data: u8, length: usize) -> Self {
        if use_ipc() {
            GenericSharedMemory(
                GenericSharedMemoryVariant::Ipc(IpcSharedMemory::from_byte(data, length)),
                None,
            )
        } else {
            GenericSharedMemory(
                GenericSharedMemoryVariant::InProcess(Arc::new(vec![data; length])),
                None,
            )
        }
    }

    /// Build a `GenericSharedMemory` from a `Vec<u8>`.
    ///
    /// In single-process mode this allows reusing the Vec and the only cost is
    /// allocating a new Arc. Prefer over `Self::from_bytes` if ownership is
    /// transferred.
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        if use_ipc() {
            GenericSharedMemory(
                GenericSharedMemoryVariant::Ipc(IpcSharedMemory::from_bytes(&bytes)),
                None,
            )
        } else {
            GenericSharedMemory(GenericSharedMemoryVariant::InProcess(Arc::new(bytes)), None)
        }
    }

    /// Build a `GenericSharedMemory` from an `Arc<Vec<u8>>`.
    ///
    /// In single-process mode this allows creating shared memory without copying.
    pub fn from_arc_vec(arc: Arc<Vec<u8>>) -> Self {
        if use_ipc() {
            GenericSharedMemory(
                GenericSharedMemoryVariant::Ipc(IpcSharedMemory::from_bytes(&arc)),
                None,
            )
        } else {
            GenericSharedMemory(GenericSharedMemoryVariant::InProcess(arc), None)
        }
    }

    /// Free operation in single process mode.
    /// If multiple `GenericSharedmemory` point to the same value this is safe to use and only effects the value currently hold.
    pub fn into_arc_vec(self) -> Arc<Vec<u8>> {
        match self.0 {
            GenericSharedMemoryVariant::Ipc(ipc_shared_memory) => {
                Arc::new(ipc_shared_memory.to_vec())
            },
            GenericSharedMemoryVariant::InProcess(arc) => arc,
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
                    // panics without descriptors left. A measure serializes the place of the
                    // region (an index, as in the message) and leaves the region alone.
                    return s.serialize_newtype_variant("GenericSharedMemory", 0, "Ipc", &0usize);
                }
                s.serialize_newtype_variant("GenericSharedMemory", 0, "Ipc", memory)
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
