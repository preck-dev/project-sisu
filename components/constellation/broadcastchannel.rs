/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashMap;

use log::warn;
use rustc_hash::FxHashMap;
use servo_base::generic_channel::GenericCallback;
use servo_base::id::{BroadcastChannelRouterId, PipelineId};
use servo_constellation_traits::BroadcastChannelMsg;
use servo_url::ImmutableOrigin;

#[derive(Default)]
pub(crate) struct BroadcastChannels {
    /// A map of broadcast routers to their Generic sender.
    routers: FxHashMap<BroadcastChannelRouterId, GenericCallback<BroadcastChannelMsg>>,

    /// A map of origin, kind of page and partition to a map of channel name to a list of relevant routers.
    channels: HashMap<ChannelsKey, HashMap<String, Vec<BroadcastChannelRouterId>>>,
}

/// An origin, whether it is that of private pages, and, for documents embedded in another site,
/// the page at the top above them. Private and ordinary pages of one origin do not hear each
/// other, and nor do an embedded document and its site.
type ChannelsKey = (ImmutableOrigin, bool, Option<PipelineId>);

impl BroadcastChannels {
    /// Add a new broadcast router.
    #[servo_tracing::instrument(skip_all)]
    pub fn new_broadcast_channel_router(
        &mut self,
        router_id: BroadcastChannelRouterId,
        broadcast_callback: GenericCallback<BroadcastChannelMsg>,
    ) {
        if self.routers.insert(router_id, broadcast_callback).is_some() {
            warn!("Multiple attempts to add BroadcastChannel router.");
        }
    }

    /// Forget the channel names of private pages.
    pub fn forget_private(&mut self) {
        self.channels.retain(|(_, is_private, _), _| !is_private);
    }

    /// Remove a broadcast router.
    #[servo_tracing::instrument(skip_all)]
    pub fn remove_broadcast_channel_router(&mut self, router_id: BroadcastChannelRouterId) {
        if self.routers.remove(&router_id).is_none() {
            warn!("Attempt to remove unknown BroadcastChannel router.");
        }
        // Also remove the router_id from the broadcast_channels list.
        for channels in self.channels.values_mut() {
            for routers in channels.values_mut() {
                routers.retain(|router| router != &router_id);
            }
        }
    }

    /// Note a new channel-name relevant to a given broadcast router.
    #[servo_tracing::instrument(skip_all)]
    pub fn new_broadcast_channel_name_in_router(
        &mut self,
        router_id: BroadcastChannelRouterId,
        channel_name: String,
        origin: ImmutableOrigin,
        is_private: bool,
        partition: Option<PipelineId>,
    ) {
        let channels = self
            .channels
            .entry((origin, is_private, partition))
            .or_default();
        let routers = channels.entry(channel_name).or_default();
        routers.push(router_id);
    }

    /// Remove a channel-name for a given broadcast router, whichever partition it is in: a
    /// router is that of one global scope.
    #[servo_tracing::instrument(skip_all)]
    pub fn remove_broadcast_channel_name_in_router(
        &mut self,
        router_id: BroadcastChannelRouterId,
        channel_name: String,
        origin: ImmutableOrigin,
        is_private: bool,
    ) {
        let mut found = false;
        for (key, channels) in self.channels.iter_mut() {
            if key.0 != origin || key.1 != is_private {
                continue;
            }
            let Some(routers) = channels.get_mut(&channel_name) else {
                continue;
            };
            found = true;
            routers.retain(|router| router != &router_id);
            if routers.is_empty() {
                channels.remove(&channel_name);
            }
        }
        if !found {
            warn!("Attempt to remove a channel name that was not added");
        }
        // What an embedded document used is not kept once it is empty.
        self.channels
            .retain(|key, channels| key.2.is_none() || !channels.is_empty());
    }

    /// Broadcast a message via routers in various event-loops.
    #[servo_tracing::instrument(skip_all)]
    pub fn schedule_broadcast(
        &self,
        router_id: BroadcastChannelRouterId,
        message: BroadcastChannelMsg,
        is_private: bool,
        partition: Option<PipelineId>,
    ) {
        let key = (message.origin.clone(), is_private, partition);
        if let Some(channels) = self.channels.get(&key) {
            let routers = match channels.get(&message.channel_name) {
                Some(routers) => routers,
                None => return warn!("Broadcast to channel name without active routers."),
            };
            for router in routers {
                // Exclude the sender of the broadcast.
                // Broadcasting locally is done at the point of sending.
                if router == &router_id {
                    continue;
                }

                if let Some(broadcast_ipc_sender) = self.routers.get(router) {
                    if broadcast_ipc_sender.send(message.clone()).is_err() {
                        warn!("Failed to broadcast message to router: {:?}", router);
                    }
                } else {
                    warn!("No sender for broadcast router: {:?}", router);
                }
            }
        } else {
            warn!("Attempt to schedule a broadcast for an origin without routers");
        }
    }
}
