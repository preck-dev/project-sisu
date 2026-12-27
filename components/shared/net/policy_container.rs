/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use content_security_policy::{CspList, Origin};
use malloc_size_of_derive::MallocSizeOf;
use serde::{Deserialize, Serialize};
use servo_url::ImmutableOrigin;

use crate::ReferrerPolicy;
use crate::request::{InsecureRequestsPolicy, UpgradeInsecureNavigations};

/// What a `blob:` URL keeps of the environment that made it, for the page that is loaded from it.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct BlobUrlPolicy {
    /// <https://html.spec.whatwg.org/multipage/#policy-containers>
    pub policy_container: PolicyContainer,
    /// <https://w3c.github.io/webappsec-upgrade-insecure-requests/#insecure-requests-policy>
    ///
    /// Not part of the policy container: a maker may have it from the page around it, with no
    /// `upgrade-insecure-requests` in its own CSP list.
    pub insecure_requests_policy: InsecureRequestsPolicy,
    /// <https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-insecure-navigations-set>
    pub upgrade_insecure_navigations_set: HashSet<UpgradeInsecureNavigations>,
}

/// When a policy container is associated with a request, it has an additional state of "Client". As
/// per the spec:
///
/// `"client" is changed to a policy container during fetching. It provides a convenient way for
/// standards to not have to set request’s policy container.`
///
/// This can be achieved with an `Option` however this struct is used with the intent to reduce
/// ambiguity when mapping our implementation to the spec.
///
/// <https://fetch.spec.whatwg.org/#concept-request-policy-container>
#[derive(Clone, Debug, Default, Deserialize, MallocSizeOf, Serialize)]
pub enum RequestPolicyContainer {
    #[default]
    Client,
    PolicyContainer(#[conditional_malloc_size_of] Arc<PolicyContainer>),
}

impl RequestPolicyContainer {
    pub fn policy_container(&self) -> Option<&PolicyContainer> {
        match self {
            RequestPolicyContainer::Client => None,
            RequestPolicyContainer::PolicyContainer(policy_container) => Some(policy_container),
        }
    }
}

/// <https://html.spec.whatwg.org/multipage/#policy-containers>
#[derive(Clone, Debug, Default, Deserialize, MallocSizeOf, Serialize)]
pub struct PolicyContainer {
    /// <https://html.spec.whatwg.org/multipage/#policy-container-csp-list>
    pub csp_list: Option<CspList>,
    /// <https://html.spec.whatwg.org/multipage/#policy-container-embedder-policy>
    pub embedder_policy: EmbedderPolicy,
    /// <https://html.spec.whatwg.org/multipage/#policy-container-referrer-policy>
    pub referrer_policy: ReferrerPolicy,
    /// The [self-origin](https://w3c.github.io/webappsec-csp/#policy-self-origin) of each of the
    /// first policies of the CSP list: those that were taken over with a `blob:` URL. A later
    /// policy reads `'self'` as the origin of the document or request that it is checked for.
    pub self_origins: Vec<ImmutableOrigin>,
}

/// The parts of `csp_list` whose policies read `'self'` alike, each with the origin that it is for
/// them: that of `self_origins` for the policies that have one there, else `origin`.
pub fn csp_lists_by_self_origin<'a>(
    csp_list: &'a CspList,
    self_origins: &[ImmutableOrigin],
    origin: &Origin,
) -> Vec<(Cow<'a, CspList>, Origin)> {
    if self_origins.is_empty() {
        return vec![(Cow::Borrowed(csp_list), origin.clone())];
    }
    let origin_of = |index: usize| {
        self_origins
            .get(index)
            .map_or_else(|| origin.clone(), |own| own.clone().into_url_origin())
    };
    let mut parts: Vec<(CspList, Origin)> = Vec::new();
    for (index, policy) in csp_list.0.iter().enumerate() {
        let own = origin_of(index);
        match parts.last_mut() {
            Some((part, last)) if *last == own => part.0.push(policy.clone()),
            _ => parts.push((CspList(vec![policy.clone()]), own)),
        }
    }
    parts
        .into_iter()
        .map(|(part, own)| (Cow::Owned(part), own))
        .collect()
}

impl PolicyContainer {
    /// Before the container is handed to a `blob:` URL that `maker` makes: the policies keep the
    /// self-origin that they have there, whatever the origin of the page that takes them over.
    pub fn keep_self_origins(&mut self, maker: &ImmutableOrigin) {
        let policies = self
            .csp_list
            .as_ref()
            .map_or(0, |csp_list| csp_list.0.len());
        self.self_origins.resize(policies, maker.clone());
    }

    pub fn set_csp_list(&mut self, csp_list: Option<CspList>) {
        self.csp_list = csp_list;
    }

    pub fn set_referrer_policy(&mut self, referrer_policy: ReferrerPolicy) {
        self.referrer_policy = referrer_policy;
    }

    pub fn get_referrer_policy(&self) -> ReferrerPolicy {
        // https://w3c.github.io/webappsec-referrer-policy/#referrer-policy-empty-string
        if self.referrer_policy == ReferrerPolicy::EmptyString {
            return ReferrerPolicy::default();
        }

        self.referrer_policy
    }
}

/// <https://html.spec.whatwg.org/multipage/#embedder-policy>
#[derive(Clone, Debug, Default, Deserialize, MallocSizeOf, Serialize)]
pub struct EmbedderPolicy {
    /// <https://html.spec.whatwg.org/multipage/#embedder-policy-value-2>
    pub value: EmbedderPolicyValue,
}

/// <https://html.spec.whatwg.org/multipage/#embedder-policy-value>
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, Serialize)]
pub enum EmbedderPolicyValue {
    /// "unsafe-none"
    #[default]
    UnsafeNone,
    /// "require-corp"
    RequireCorp,
    // TODO "credentialless"
}
