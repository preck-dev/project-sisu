/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
use dom_struct::dom_struct;
use js::context::JSContext;
use js::conversions::ToJSValConvertible;
use js::gc::MutableHandleValue;
use js::jsapi::Heap;
use js::jsval::{JSVal, UndefinedValue};
use js::rust::HandleValue;
use profile_traits::generic_callback::GenericCallback;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::IDBIndexBinding::IDBIndexMethods;
use script_bindings::codegen::GenericBindings::IDBTransactionBinding::IDBTransactionMode;
use script_bindings::domstring::TracedDOMString;
use script_bindings::error::{Error, ErrorResult, Fallible};
use script_bindings::reflector::{Reflector, reflect_dom_object};
use script_bindings::str::DOMString;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::SendError;
use storage_traits::indexeddb::{
    AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, BackendResult,
    IndexedDBKeyRange, IndexedDBKeyType, IndexedDBRecord, IndexedDBThreadMsg, IndexedDBTxnMode,
};

use crate::dom::bindings::codegen::Bindings::IDBCursorBinding::IDBCursorDirection;
use crate::dom::bindings::codegen::Bindings::IDBObjectStoreBinding::IDBObjectStoreMethods;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::globalscope::GlobalScope;
use crate::dom::idbobjectstore::KeyPath;
use crate::dom::indexeddb::idbcursor::{IDBCursor, IterationParam, ObjectStoreOrIndex};
use crate::dom::indexeddb::idbcursorwithvalue::IDBCursorWithValue;
use crate::dom::indexeddb::idbobjectstore::IDBObjectStore;
use crate::dom::indexeddb::idbrequest::{
    IDBRequest, IdbResult, RequestListener, read_record_value,
};
use crate::dom::indexeddb::idbtransaction::IDBTransaction;
use crate::dom::indexeddb::key::{
    convert_value_to_key_range, extract_index_keys, map_backend_error_to_dom_error,
};
use crate::realms::enter_auto_realm;

#[dom_struct]
pub(crate) struct IDBIndex {
    reflector_: Reflector,
    object_store: Dom<IDBObjectStore>,
    name: DomRefCell<TracedDOMString>,
    multi_entry: bool,
    unique: bool,
    key_path: KeyPath,
    #[ignore_malloc_size_of = "mozjs"]
    cached_key_path: Heap<JSVal>,
}

impl IDBIndex {
    pub fn new_inherited(
        object_store: &IDBObjectStore,
        name: DOMString,
        multi_entry: bool,
        unique: bool,
        key_path: KeyPath,
    ) -> IDBIndex {
        IDBIndex {
            reflector_: Reflector::new(),
            object_store: Dom::from_ref(object_store),
            name: DomRefCell::new(name.traced()),
            multi_entry,
            unique,
            key_path,
            cached_key_path: Heap::default(),
        }
    }

    pub fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        object_store: &IDBObjectStore,
        name: DOMString,
        multi_entry: bool,
        unique: bool,
        key_path: KeyPath,
    ) -> DomRoot<IDBIndex> {
        reflect_dom_object(
            cx,
            Box::new(IDBIndex::new_inherited(
                object_store,
                name,
                multi_entry,
                unique,
                key_path,
            )),
            global,
        )
    }

    pub(crate) fn key_path(&self) -> &KeyPath {
        &self.key_path
    }

    pub(crate) fn is_multi_entry(&self) -> bool {
        self.multi_entry
    }

    pub(crate) fn object_store(&self) -> DomRoot<IDBObjectStore> {
        DomRoot::from_ref(&self.object_store)
    }

    pub(crate) fn verify_not_deleted(&self) -> ErrorResult {
        let stored_name = self.name.borrow().clone().root();
        let transaction = self.object_store.transaction();
        if !self.object_store.has_index(&stored_name) ||
            !transaction
                .get_db()
                .object_store_exists(&self.object_store.get_name())
        {
            return Err(Error::InvalidState(Some(
                "Index or its object store has been deleted".to_owned(),
            )));
        }
        Ok(())
    }

    /// The checks that the reads of an index start with, then the range of the query.
    fn query_range(
        &self,
        cx: &mut JSContext,
        query: HandleValue,
        null_disallowed: bool,
    ) -> Fallible<IndexedDBKeyRange> {
        self.verify_not_deleted()?;
        let transaction = self.object_store.transaction();
        if !transaction.is_active() || !transaction.is_usable() {
            return Err(Error::TransactionInactive(Some(
                "Transaction is not active".to_owned(),
            )));
        }
        convert_value_to_key_range(cx, query, Some(null_disallowed))
    }

    /// Asks for what `operation_fn` names, read through this index.
    fn read<T>(
        &self,
        cx: &mut JSContext,
        operation_fn: impl FnOnce(GenericCallback<BackendResult<T>>) -> AsyncReadOnlyOperation,
    ) -> Fallible<DomRoot<IDBRequest>>
    where
        T: Into<IdbResult> + for<'a> Deserialize<'a> + Serialize + Send + Sync + 'static,
    {
        let index_name = self.name.borrow().clone().root().to_string();
        IDBRequest::execute_async(
            cx,
            &self.object_store,
            |callback| AsyncOperation::ReadOnlyIndex {
                index_name,
                operation: operation_fn(callback),
            },
            None,
            None,
        )
    }

    /// Fills the new index from the records that its store already has: reads them all, works
    /// out their keys and sends the keys back. What the transaction asks for in the meantime
    /// waits, so that it finds the index full.
    pub(crate) fn fill(index: &IDBIndex, index_name: String) -> ErrorResult {
        let transaction = index.object_store.transaction();
        let store_name = index.object_store.Name().to_string();
        let request_id = transaction.allocate_request_id();
        transaction.add_request();

        let global = transaction.global();
        let task_source = global
            .task_manager()
            .database_access_task_source()
            .to_sendable();
        let trusted = Trusted::new(index);
        let callback = GenericCallback::new(
            move |message: Result<BackendResult<Vec<IndexedDBRecord>>, SendError>| {
                let trusted = trusted.clone();
                let store_name = store_name.clone();
                let index_name = index_name.clone();
                task_source.queue(task!(fill_index: move |cx| {
                    let Ok(records) = message else {
                        return;
                    };
                    trusted
                        .root()
                        .send_entries(cx, store_name, index_name, request_id, records);
                }));
            },
        )
        .expect("Could not create callback");

        let message = index.message_of_filling(
            index.object_store.Name().to_string(),
            request_id,
            AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Iterate {
                callback,
                key_range: IndexedDBKeyRange::default(),
                limit: None,
            }),
        );
        transaction
            .send_in_order(message, true)
            .map_err(|_| Error::Operation(Some("The storage thread has left.".to_owned())))
    }

    fn message_of_filling(
        &self,
        store_name: String,
        request_id: u64,
        operation: AsyncOperation,
    ) -> IndexedDBThreadMsg {
        let transaction = self.object_store.transaction();
        IndexedDBThreadMsg::Async(
            self.global().origin().immutable().clone(),
            String::from(transaction.get_db_name()),
            store_name,
            transaction.get_serial_number(),
            request_id,
            IndexedDBTxnMode::Versionchange,
            operation,
        )
    }

    /// The keys of the records in this index.
    fn entries_of(
        &self,
        cx: &mut JSContext,
        records: Vec<IndexedDBRecord>,
    ) -> Fallible<Vec<(IndexedDBKeyType, Vec<IndexedDBKeyType>)>> {
        let global = self.global();
        let mut realm = enter_auto_realm(cx, self);
        let cx: &mut JSContext = &mut realm;
        records
            .into_iter()
            .map(|record| {
                rooted!(&in(cx) let mut value = UndefinedValue());
                read_record_value(cx, &global, &record.value, value.handle_mut())?;
                let keys =
                    extract_index_keys(cx, value.handle(), &self.key_path, self.multi_entry)?;
                Ok((record.primary_key, keys))
            })
            .collect()
    }

    fn send_entries(
        &self,
        cx: &mut JSContext,
        store_name: String,
        index_name: String,
        request_id: u64,
        records: BackendResult<Vec<IndexedDBRecord>>,
    ) {
        let transaction = self.object_store.transaction();
        // An aborted transaction has answered what waited.
        if !transaction.is_usable() && !transaction.is_committing() {
            return;
        }
        let records = records
            .map_err(map_backend_error_to_dom_error)
            .and_then(|records| self.entries_of(cx, records));
        let records = match records {
            Ok(records) => records,
            Err(error) => return Self::filling_failed(cx, &transaction, error),
        };

        let task_source = self
            .global()
            .task_manager()
            .database_access_task_source()
            .to_sendable();
        let trusted = Trusted::new(&*transaction);
        let callback =
            GenericCallback::new(move |message: Result<BackendResult<()>, SendError>| {
                let trusted = trusted.clone();
                task_source.queue(task!(index_filled: move |cx| {
                    let transaction = trusted.root();
                    match message {
                        Ok(Ok(())) => {
                            transaction.index_filled();
                            transaction.request_finished();
                            RequestListener::send_request_handled(cx, &transaction, request_id);
                        },
                        Ok(Err(error)) => {
                            let error = map_backend_error_to_dom_error(error);
                            IDBIndex::filling_failed(cx, &transaction, error);
                        },
                        Err(_) => {},
                    }
                }));
            })
            .expect("Could not create callback");

        transaction.send_to_fill_index(self.message_of_filling(
            store_name,
            request_id,
            AsyncOperation::ReadWrite(AsyncReadWriteOperation::FillIndex {
                callback,
                index_name,
                records,
            }),
        ));
    }

    /// An index that cannot be filled, for one because it is unique and the records are not,
    /// aborts the upgrade.
    fn filling_failed(cx: &mut JSContext, transaction: &IDBTransaction, error: Error) {
        transaction.initiate_abort(cx, error);
        transaction.request_backend_abort();
        transaction.request_finished();
    }

    /// <https://www.w3.org/TR/IndexedDB-3/#dom-idbindex-opencursor>
    /// <https://www.w3.org/TR/IndexedDB-3/#dom-idbindex-openkeycursor>
    fn open_cursor(
        &self,
        cx: &mut JSContext,
        query: HandleValue,
        direction: IDBCursorDirection,
        key_only: bool,
    ) -> Fallible<DomRoot<IDBRequest>> {
        // Step 1. Let transaction be this’s object store's transaction.
        let transaction = self.object_store.transaction();

        // Step 2. If index or its object store has been deleted, throw an "InvalidStateError" DOMException.
        self.verify_not_deleted()?;

        // Step 3. If transaction is not active, throw a "TransactionInactiveError" DOMException.
        if !transaction.is_active() || !transaction.is_usable() {
            return Err(Error::TransactionInactive(Some(
                "Transaction is not active".to_owned(),
            )));
        }

        // Step 4. Let range be the result of running the steps to convert a value to a key range with query.
        let range = convert_value_to_key_range(cx, query, Some(false))?;

        // Step 5. Let cursor be a new cursor with transaction, direction, source: Index, range.
        let cursor = if key_only {
            IDBCursor::new(
                cx,
                &self.global(),
                &transaction,
                direction,
                false,
                ObjectStoreOrIndex::Index(Dom::from_ref(self)),
                range.clone(),
                key_only,
            )
        } else {
            DomRoot::upcast(IDBCursorWithValue::new(
                cx,
                &self.global(),
                &transaction,
                direction,
                false,
                ObjectStoreOrIndex::Index(Dom::from_ref(self)),
                range.clone(),
                key_only,
            ))
        };

        // Step 6. Asynchronously execute a request with iteration_param.
        let iteration_param = IterationParam {
            cursor: Trusted::new(&cursor),
            key: None,
            primary_key: None,
            count: None,
        };

        let index_name = self.name.borrow().clone().root().to_string();
        IDBRequest::execute_async(
            cx,
            &self.object_store,
            |callback| AsyncOperation::ReadOnlyIndex {
                index_name,
                operation: AsyncReadOnlyOperation::Iterate {
                    callback,
                    key_range: range,
                    // An index can have many records for one key: it is given the whole range.
                    limit: None,
                },
            },
            None,
            Some(iteration_param),
        )
        .inspect(|request| cursor.set_request(request))
    }
}

impl IDBIndexMethods<crate::DomTypeHolder> for IDBIndex {
    /// <https://w3c.github.io/IndexedDB/#dom-idbindex-get>
    fn Get(&self, cx: &mut JSContext, query: HandleValue) -> Fallible<DomRoot<IDBRequest>> {
        let key_range = self.query_range(cx, query, true)?;
        self.read(cx, |callback| AsyncReadOnlyOperation::GetItem {
            callback,
            key_range,
        })
    }

    /// <https://w3c.github.io/IndexedDB/#dom-idbindex-getkey>
    fn GetKey(&self, cx: &mut JSContext, query: HandleValue) -> Fallible<DomRoot<IDBRequest>> {
        let key_range = self.query_range(cx, query, true)?;
        self.read(cx, |callback| AsyncReadOnlyOperation::GetKey {
            callback,
            key_range,
        })
    }

    /// <https://w3c.github.io/IndexedDB/#dom-idbindex-getall>
    fn GetAll(
        &self,
        cx: &mut JSContext,
        query: HandleValue,
        count: Option<u32>,
    ) -> Fallible<DomRoot<IDBRequest>> {
        let key_range = self.query_range(cx, query, false)?;
        self.read(cx, |callback| AsyncReadOnlyOperation::GetAllItems {
            callback,
            key_range,
            count,
        })
    }

    /// <https://w3c.github.io/IndexedDB/#dom-idbindex-getallkeys>
    fn GetAllKeys(
        &self,
        cx: &mut JSContext,
        query: HandleValue,
        count: Option<u32>,
    ) -> Fallible<DomRoot<IDBRequest>> {
        let key_range = self.query_range(cx, query, false)?;
        self.read(cx, |callback| AsyncReadOnlyOperation::GetAllKeys {
            callback,
            key_range,
            count,
        })
    }

    /// <https://w3c.github.io/IndexedDB/#dom-idbindex-count>
    fn Count(&self, cx: &mut JSContext, query: HandleValue) -> Fallible<DomRoot<IDBRequest>> {
        let key_range = self.query_range(cx, query, false)?;
        self.read(cx, |callback| AsyncReadOnlyOperation::Count {
            callback,
            key_range,
        })
    }

    /// <https://www.w3.org/TR/IndexedDB/#dom-idbindex-name>
    fn Name(&self) -> DOMString {
        self.name.borrow().clone().root()
    }

    /// <https://www.w3.org/TR/IndexedDB/#ref-for-dom-idbindex-name%E2%91%A2>
    fn SetName(&self, name: DOMString) -> ErrorResult {
        // Step 1: Let name be the given value.
        // Step 2: Let transaction be this’s transaction.
        let transaction = self.object_store.transaction();

        // Step 3: Let index be this’s index.
        // We do not have an explicit object representing the underlying index.

        // Step 4: If transaction is not an upgrade transaction, throw an "InvalidStateError" DOMException.
        if transaction.get_mode() != IDBTransactionMode::Versionchange {
            return Err(Error::InvalidState(Some(
                "Transaction is not an upgrade transaction".to_owned(),
            )));
        }

        // Step 5: If transaction’s state is not active, then throw a "TransactionInactiveError" DOMException.
        if !transaction.is_active() {
            return Err(Error::TransactionInactive(Some(
                "Transaction is not active while updating index name".to_owned(),
            )));
        }

        // Step 6: If index or index’s object store has been deleted, throw an "InvalidStateError" DOMException.
        let mut stored_name = self.name.borrow_mut();
        if !self.object_store.has_index(&stored_name) ||
            !transaction
                .get_db()
                .object_store_exists(&self.object_store.get_name())
        {
            return Err(Error::InvalidState(Some(
                "Index or its object store has been deleted".to_owned(),
            )));
        }

        // Step 7: If index’s name is equal to name, terminate these steps.
        if *stored_name == *name {
            return Ok(());
        }

        // Step 8: If an index named name already exists in index’s object store, throw a "ConstraintError" DOMException.
        if self.object_store.has_index(&name) {
            return Err(Error::Constraint(Some(
                "An index with the given name already exists".to_owned(),
            )));
        }

        // Step 9: Set index’s name to name.
        self.object_store.rename_index(&stored_name, &name);

        // Step 10: Set this’s name to name.
        *stored_name = name.traced();
        Ok(())
    }

    /// <https://www.w3.org/TR/IndexedDB/#dom-idbindex-objectstore>
    fn ObjectStore(&self) -> DomRoot<IDBObjectStore> {
        self.object_store.as_rooted()
    }

    /// <https://www.w3.org/TR/IndexedDB/#dom-idbindex-multientry>
    fn MultiEntry(&self) -> bool {
        self.multi_entry
    }

    /// <https://www.w3.org/TR/IndexedDB/#dom-idbindex-unique>
    fn Unique(&self) -> bool {
        self.unique
    }

    /// <https://www.w3.org/TR/IndexedDB/#dom-idbindex-keypath>
    fn KeyPath(&self, cx: &mut JSContext, mut retval: MutableHandleValue) {
        if self.cached_key_path.get().is_undefined() {
            match &self.key_path {
                KeyPath::String(string) => string.to_jsval(cx, retval.reborrow()),
                KeyPath::StringSequence(sequence) => sequence.to_jsval(cx, retval.reborrow()),
            }
            self.cached_key_path.set(retval.get());
        } else {
            retval.set(self.cached_key_path.get());
        }
    }

    /// <https://www.w3.org/TR/IndexedDB-3/#dom-idbindex-opencursor>
    fn OpenCursor(
        &self,
        cx: &mut JSContext,
        query: HandleValue,
        direction: IDBCursorDirection,
    ) -> Fallible<DomRoot<IDBRequest>> {
        self.open_cursor(cx, query, direction, false)
    }

    /// <https://www.w3.org/TR/IndexedDB-3/#dom-idbindex-openkeycursor>
    fn OpenKeyCursor(
        &self,
        cx: &mut JSContext,
        query: HandleValue,
        direction: IDBCursorDirection,
    ) -> Fallible<DomRoot<IDBRequest>> {
        self.open_cursor(cx, query, direction, true)
    }
}
