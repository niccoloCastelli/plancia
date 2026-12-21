//! What a person keeps at hand in a cluster: saved views and pinned
//! resources. Both live in the settings file; this is how they are
//! written there and the questions that need no cluster to answer.
//!
//! A saved view is a list as it was arranged, under a name: the kind it
//! lists, the namespaces chosen, the text of the filter and the columns
//! (which show, in which order and how wide, and what the list is sorted
//! by). It belongs to one cluster, or to every cluster.
//!
//! A pin is one object: a pod, a config map, a release of Helm. It is
//! named by its cluster and by group, version, kind, namespace and name,
//! so it still means the same object after the object was deleted and
//! made again.
//!
//! Favourites are something else: a favourite is a cluster, kept first
//! in the cluster bar.

use serde::{Deserialize, Serialize};

use crate::settings::ColumnSettings;

/// What a list is sorted by, by the title of the column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSort {
    pub column: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub descending: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A list as it was arranged, kept under a name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SavedView {
    pub name: String,
    /// The kind the view lists, by the name `kubectl` gives it (`pods`,
    /// `deployments.apps`).
    pub kind: String,
    /// The namespaces chosen; none means all of them. A view of a kind
    /// that is not namespaced has none and leaves the choice alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub namespaces: Vec<String>,
    /// The text of the filter, as typed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    /// The columns hidden, their widths and their order.
    #[serde(default, skip_serializing_if = "ColumnSettings::is_empty")]
    pub columns: ColumnSettings,
    /// What the list is sorted by; none for a list that is not sorted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<SavedSort>,
}

impl SavedView {
    /// The namespaces of the view that are among `existing`, the
    /// namespaces of a cluster, and the ones that are not.
    pub fn namespaces_in(&self, existing: &[String]) -> (Vec<String>, Vec<String>) {
        self.namespaces.iter().cloned().partition(|namespace| existing.contains(namespace))
    }

    /// Whether `other` arranges its list the same way, whatever the two
    /// are called.
    pub fn same_arrangement(&self, other: &SavedView) -> bool {
        self.kind == other.kind
            && self.namespaces == other.namespaces
            && self.filter.trim() == other.filter.trim()
            && self.columns == other.columns
            && self.sort == other.sort
    }
}

/// The names a view cannot take: none at all, and one that is only
/// spaces. Returns the name as it is kept.
pub fn view_name(typed: &str) -> Option<String> {
    Some(typed.trim().to_string()).filter(|name| !name.is_empty())
}

/// One pinned object.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Pin {
    /// The API group; empty for the core group.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub version: String,
    pub kind: String,
    /// None for an object that is not in a namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub name: String,
}

/// The group and kind a release of Helm is pinned under. A release is
/// not an object of the cluster: Helm keeps it in Secrets.
pub const HELM_GROUP: &str = "helm.sh";
pub const HELM_RELEASE: &str = "Release";

impl Pin {
    pub fn new(group: &str, version: &str, kind: &str, namespace: Option<&str>, name: &str) -> Self {
        Self {
            group: group.to_string(),
            version: version.to_string(),
            kind: kind.to_string(),
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        }
    }

    /// The pin of a release of Helm.
    pub fn release(namespace: &str, name: &str) -> Self {
        Self::new(HELM_GROUP, "v1", HELM_RELEASE, Some(namespace), name)
    }

    pub fn is_release(&self) -> bool {
        self.group == HELM_GROUP && self.kind == HELM_RELEASE
    }

    /// Whether this pins the object of this group, kind, namespace and
    /// name. The version is not part of what an object is: a cluster
    /// that serves the kind in a newer version still has the object.
    pub fn is(&self, group: &str, kind: &str, namespace: Option<&str>, name: &str) -> bool {
        self.group == group && self.kind == kind && self.namespace.as_deref() == namespace && self.name == name
    }

    /// Whether the two pin the same object.
    pub fn same(&self, other: &Pin) -> bool {
        self.is(&other.group, &other.kind, other.namespace.as_deref(), &other.name)
    }

    /// `namespace/name`, or the name alone.
    pub fn place(&self) -> String {
        match &self.namespace {
            Some(namespace) => format!("{namespace}/{}", self.name),
            None => self.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_sorts_out_the_namespaces_a_cluster_does_not_have() {
        let view = SavedView {
            name: "Shop".into(),
            kind: "pods".into(),
            namespaces: vec!["shop".into(), "gone".into(), "billing".into()],
            ..SavedView::default()
        };
        let existing = vec!["billing".to_string(), "default".to_string(), "shop".to_string()];
        let (kept, missing) = view.namespaces_in(&existing);
        assert_eq!(kept, ["shop", "billing"], "in the order of the view");
        assert_eq!(missing, ["gone"]);
        assert_eq!(view.namespaces_in(&[]), (Vec::new(), view.namespaces.clone()));
    }

    #[test]
    fn two_views_are_arranged_the_same_whatever_their_names() {
        let view = SavedView {
            name: "One".into(),
            kind: "pods".into(),
            filter: "api".into(),
            sort: Some(SavedSort { column: "Age".into(), descending: true }),
            ..SavedView::default()
        };
        let other = SavedView { name: "Two".into(), filter: " api ".into(), ..view.clone() };
        assert!(view.same_arrangement(&other), "the filter is compared as the list reads it");
        assert!(!view.same_arrangement(&SavedView { sort: None, ..view.clone() }));
        assert!(!view.same_arrangement(&SavedView { kind: "services".into(), ..view.clone() }));
        assert!(!view.same_arrangement(&SavedView { namespaces: vec!["shop".into()], ..view.clone() }));
    }

    #[test]
    fn a_view_needs_a_name() {
        assert_eq!(view_name("  Crashing pods "), Some("Crashing pods".to_string()));
        assert_eq!(view_name("   "), None);
        assert_eq!(view_name(""), None);
    }

    #[test]
    fn a_pin_is_the_same_object_in_any_version() {
        let pin = Pin::new("apps", "v1", "Deployment", Some("shop"), "web");
        assert!(pin.is("apps", "Deployment", Some("shop"), "web"));
        assert!(pin.same(&Pin::new("apps", "v1beta2", "Deployment", Some("shop"), "web")));
        assert!(!pin.is("apps", "Deployment", Some("billing"), "web"));
        assert!(!pin.is("apps", "StatefulSet", Some("shop"), "web"));
        assert!(!pin.is("", "Deployment", Some("shop"), "web"));
        assert_eq!(pin.place(), "shop/web");
        let node = Pin::new("", "v1", "Node", None, "node-1");
        assert_eq!(node.place(), "node-1");
        assert!(Pin::release("shop", "web").is_release());
        assert!(!pin.is_release());
    }
}
