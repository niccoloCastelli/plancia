//! API discovery: which kinds a cluster serves.
//!
//! Built-in kinds and custom resources come out of the same discovery
//! documents and take the same path through the store and the views. The
//! catalog keeps one entry per kind, at the version the server prefers,
//! and only kinds that can be listed and watched.

use std::collections::HashSet;

use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::api::{Api, ListParams};
use kube::discovery::{ApiResource, Discovery, Scope, verbs};

/// One kind of resource a cluster serves.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceKind {
    /// The API group; empty for the core group.
    pub group: String,
    pub version: String,
    /// The PascalCase kind, e.g. `Deployment`.
    pub kind: String,
    /// The plural resource name used in URLs, e.g. `deployments`.
    pub plural: String,
    pub namespaced: bool,
    /// Defined by a CustomResourceDefinition rather than built in.
    pub custom: bool,
}

impl ResourceKind {
    pub fn new(group: &str, version: &str, kind: &str, plural: &str, namespaced: bool) -> Self {
        Self {
            group: group.to_string(),
            version: version.to_string(),
            kind: kind.to_string(),
            plural: plural.to_string(),
            namespaced,
            custom: !is_builtin_group(group),
        }
    }

    /// `v1` for the core group, `group/version` otherwise.
    pub fn api_version(&self) -> String {
        if self.group.is_empty() { self.version.clone() } else { format!("{}/{}", self.group, self.version) }
    }

    /// The name `kubectl` accepts: `pods`, `deployments.apps`.
    pub fn id(&self) -> String {
        if self.group.is_empty() { self.plural.clone() } else { format!("{}.{}", self.plural, self.group) }
    }

    /// Whether this is the kind `kind` of API group `group`.
    pub fn is(&self, group: &str, kind: &str) -> bool {
        self.group == group && self.kind == kind
    }

    pub(crate) fn api_resource(&self) -> ApiResource {
        ApiResource {
            group: self.group.clone(),
            version: self.version.clone(),
            api_version: self.api_version(),
            kind: self.kind.clone(),
            plural: self.plural.clone(),
        }
    }
}

/// A guess at whether an API group is built into Kubernetes, used when the
/// list of CustomResourceDefinitions cannot be read.
fn is_builtin_group(group: &str) -> bool {
    group.is_empty() || !group.contains('.') || group.ends_with(".k8s.io")
}

/// Every kind a cluster serves that can be listed and watched, sorted by
/// group and kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiCatalog {
    kinds: Vec<ResourceKind>,
}

impl ApiCatalog {
    pub fn from_kinds(mut kinds: Vec<ResourceKind>) -> Self {
        kinds.sort();
        kinds.dedup();
        Self { kinds }
    }

    pub fn kinds(&self) -> &[ResourceKind] {
        &self.kinds
    }

    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    pub fn find(&self, group: &str, kind: &str) -> Option<&ResourceKind> {
        self.kinds.iter().find(|k| k.is(group, kind))
    }

    /// Find a kind the way `kubectl` names it, ignoring case: the plural
    /// (`pods`), `plural.group` (`deployments.apps`) or the kind (`Pod`).
    /// A bare name prefers built-in kinds over custom ones.
    pub fn lookup(&self, name: &str) -> Option<&ResourceKind> {
        let name = name.to_lowercase();
        let matches = |k: &&ResourceKind| k.id() == name || k.plural == name || k.kind.to_lowercase() == name;
        self.kinds.iter().filter(|k| !k.custom).find(matches).or_else(|| self.kinds.iter().find(matches))
    }

    /// The custom kinds, in catalog order (by group, then kind).
    pub fn custom(&self) -> impl Iterator<Item = &ResourceKind> {
        self.kinds.iter().filter(|k| k.custom)
    }
}

/// Ask the server what it serves. Two requests with aggregated discovery
/// (Kubernetes 1.26 and newer), one per group version on older servers,
/// plus a metadata-only list of the CustomResourceDefinitions to tell
/// custom kinds from built-in ones.
pub(crate) async fn discover(client: &kube::Client) -> Result<ApiCatalog, kube::Error> {
    let crds = async {
        let api: Api<CustomResourceDefinition> = Api::all(client.clone());
        // Forbidden or absent: fall back to guessing from the group name.
        api.list_metadata(&ListParams::default())
            .await
            .ok()
            .map(|list| list.items.into_iter().filter_map(|crd| crd.metadata.name).collect::<HashSet<String>>())
    };
    let groups = async {
        match Discovery::new(client.clone()).run_aggregated().await {
            Ok(discovery) => Ok(discovery),
            Err(_) => Discovery::new(client.clone()).run().await,
        }
    };
    let (crds, discovery) = tokio::join!(crds, groups);
    let discovery = discovery?;

    let mut kinds = Vec::new();
    for group in discovery.groups() {
        for (resource, capabilities) in group.recommended_resources() {
            if !capabilities.supports_operation(verbs::LIST) || !capabilities.supports_operation(verbs::WATCH) {
                continue;
            }
            let mut kind = ResourceKind::new(
                &resource.group,
                &resource.version,
                &resource.kind,
                &resource.plural,
                capabilities.scope == Scope::Namespaced,
            );
            if let Some(crds) = &crds {
                kind.custom = crds.contains(&kind.id());
            }
            kinds.push(kind);
        }
    }
    Ok(ApiCatalog::from_kinds(kinds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> ApiCatalog {
        ApiCatalog::from_kinds(vec![
            ResourceKind::new("example.test", "v1", "Pod", "pods", true),
            ResourceKind::new("apps", "v1", "Deployment", "deployments", true),
            ResourceKind::new("", "v1", "Pod", "pods", true),
            ResourceKind::new("", "v1", "Node", "nodes", false),
            ResourceKind::new("", "v1", "Node", "nodes", false),
        ])
    }

    #[test]
    fn kinds_are_sorted_and_unique() {
        let ids: Vec<String> = catalog().kinds().iter().map(ResourceKind::id).collect();
        assert_eq!(ids, ["nodes", "pods", "deployments.apps", "pods.example.test"]);
    }

    #[test]
    fn api_version_and_id_follow_kubectl() {
        let catalog = catalog();
        let pod = catalog.find("", "Pod").unwrap();
        assert_eq!((pod.api_version().as_str(), pod.id().as_str()), ("v1", "pods"));
        let deployment = catalog.find("apps", "Deployment").unwrap();
        assert_eq!((deployment.api_version().as_str(), deployment.id().as_str()), ("apps/v1", "deployments.apps"));
    }

    #[test]
    fn lookup_accepts_plural_kind_and_qualified_names() {
        let catalog = catalog();
        assert_eq!(catalog.lookup("pods").unwrap().group, "", "a bare name prefers the built-in kind");
        assert_eq!(catalog.lookup("Pod").unwrap().group, "");
        assert_eq!(catalog.lookup("pods.example.test").unwrap().group, "example.test");
        assert_eq!(catalog.lookup("DEPLOYMENTS.apps").unwrap().kind, "Deployment");
        assert!(catalog.lookup("widgets").is_none());
    }

    #[test]
    fn custom_kinds_are_guessed_from_the_group_without_a_crd_list() {
        let catalog = catalog();
        let custom: Vec<String> = catalog.custom().map(ResourceKind::id).collect();
        assert_eq!(custom, ["pods.example.test"]);
        assert!(!ResourceKind::new("storage.k8s.io", "v1", "StorageClass", "storageclasses", false).custom);
    }
}
