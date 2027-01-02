/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! StorageManager requests on client storage connections.
//!
//! <https://storage.spec.whatwg.org/#storagemanager>

use storage_traits::client_storage::connection::{StorageManagerRequest, StorageManagerResponse};
use vedro::RegistryEngine;

use super::origin::OriginState;
use crate::quota::Quota;

/// <https://storage.spec.whatwg.org/#storagemanager>
pub(super) fn handle_storage_manager_request<E: RegistryEngine>(
    engine: &mut E,
    quota: &Quota,
    origin: &OriginState,
    request: StorageManagerRequest,
) -> StorageManagerResponse {
    let origin = &origin.serialized_origin;
    match request {
        StorageManagerRequest::Persisted => {
            StorageManagerResponse::Persisted(engine.persisted(origin))
        },
        StorageManagerRequest::Persist { permission_granted } => {
            let persisted = engine.persist(origin, permission_granted);
            // A persistent site is not deleted to make room.
            quota.set_persistent(engine.persistent_origins().ok());
            StorageManagerResponse::Persist(persisted)
        },
        StorageManagerRequest::Estimate => {
            StorageManagerResponse::Estimate(Ok(quota.estimate(origin)))
        },
    }
}
