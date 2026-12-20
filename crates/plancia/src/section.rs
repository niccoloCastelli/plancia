//! The sidebar sections of a cluster tab, in the OpenLens grouping, and
//! the kinds each one lists.

use plancia_core::{ApiCatalog, ResourceKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Cluster,
    Nodes,
    Workloads,
    Config,
    Network,
    Storage,
    Namespaces,
    Events,
    Helm,
    ArgoCd,
    AccessControl,
    CustomResources,
    Automations,
    /// The port-forwards of the cluster. It is not an entry of its own in
    /// the left menu: it shows inside the Network group, after its kinds.
    PortForwards,
}

impl Section {
    pub const ALL: [Section; 14] = [
        Section::Cluster,
        Section::Nodes,
        Section::Workloads,
        Section::Config,
        Section::Network,
        Section::Storage,
        Section::Namespaces,
        Section::Events,
        Section::Helm,
        Section::ArgoCd,
        Section::AccessControl,
        Section::CustomResources,
        Section::Automations,
        Section::PortForwards,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Cluster => "Overview",
            Section::Nodes => "Nodes",
            Section::Workloads => "Workloads",
            Section::Config => "Config",
            Section::Network => "Network",
            Section::Storage => "Storage",
            Section::Namespaces => "Namespaces",
            Section::Events => "Events",
            Section::Helm => "Helm",
            Section::ArgoCd => "Argo CD",
            Section::AccessControl => "Access Control",
            Section::CustomResources => "Custom Resources",
            Section::Automations => "Automations",
            Section::PortForwards => "Port forwards",
        }
    }

    /// The group of the left menu the section shows in, for a section
    /// that is an entry of another one's group.
    pub fn inside(self) -> Option<Section> {
        (self == Section::PortForwards).then_some(Section::Network)
    }

    /// The sections that show as entries of this one's group, after its
    /// kinds.
    pub fn extras(self) -> &'static [Section] {
        match self {
            Section::Network => &[Section::PortForwards],
            _ => &[],
        }
    }

    /// The name of the section in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Section::Cluster => "cluster",
            Section::Nodes => "nodes",
            Section::Workloads => "workloads",
            Section::Config => "config",
            Section::Network => "network",
            Section::Storage => "storage",
            Section::Namespaces => "namespaces",
            Section::Events => "events",
            Section::Helm => "helm",
            Section::ArgoCd => "argo-cd",
            Section::AccessControl => "access-control",
            Section::CustomResources => "custom-resources",
            Section::Automations => "automations",
            Section::PortForwards => "port-forwards",
        }
    }

    /// Whether the sidebar shows the section as a group of kinds rather
    /// than as one item.
    pub fn is_group(self) -> bool {
        matches!(
            self,
            Section::Workloads
                | Section::Config
                | Section::Network
                | Section::Storage
                | Section::AccessControl
                | Section::CustomResources
        )
    }

    /// For a section that is not built yet: the roadmap milestone that
    /// brings it (docs/spec.md, "Development steps"). Every section is
    /// built now, so this is `None` for all of them; it stays for the
    /// next section that is planned before it is built.
    pub fn planned(self) -> Option<&'static str> {
        None
    }

    /// Whether the section is a resource browser: a choice of kinds and
    /// the list of the chosen one.
    pub fn browses(self) -> bool {
        self.planned().is_none()
            && !matches!(
                self,
                Section::Cluster | Section::Helm | Section::ArgoCd | Section::Automations | Section::PortForwards
            )
    }

    /// The built-in kinds a section lists, as `(group, kind, label)`, in
    /// menu order. Custom Resources has none: its kinds come from discovery.
    pub fn builtin_kinds(self) -> &'static [(&'static str, &'static str, &'static str)] {
        const RBAC: &str = "rbac.authorization.k8s.io";
        const ADMISSION: &str = "admissionregistration.k8s.io";
        match self {
            Section::Nodes => &[("", "Node", "Nodes")],
            Section::Workloads => &[
                ("", "Pod", "Pods"),
                ("apps", "Deployment", "Deployments"),
                ("apps", "DaemonSet", "DaemonSets"),
                ("apps", "StatefulSet", "StatefulSets"),
                ("apps", "ReplicaSet", "ReplicaSets"),
                ("batch", "Job", "Jobs"),
                ("batch", "CronJob", "CronJobs"),
            ],
            Section::Config => &[
                ("", "ConfigMap", "ConfigMaps"),
                ("", "Secret", "Secrets"),
                ("", "ResourceQuota", "Resource quotas"),
                ("", "LimitRange", "Limit ranges"),
                ("autoscaling", "HorizontalPodAutoscaler", "HPAs"),
                ("policy", "PodDisruptionBudget", "Disruption budgets"),
                ("scheduling.k8s.io", "PriorityClass", "Priority classes"),
                ("node.k8s.io", "RuntimeClass", "Runtime classes"),
                ("coordination.k8s.io", "Lease", "Leases"),
                (ADMISSION, "MutatingWebhookConfiguration", "Mutating webhooks"),
                (ADMISSION, "ValidatingWebhookConfiguration", "Validating webhooks"),
            ],
            Section::Network => &[
                ("", "Service", "Services"),
                ("discovery.k8s.io", "EndpointSlice", "Endpoint slices"),
                ("networking.k8s.io", "Ingress", "Ingresses"),
                ("networking.k8s.io", "IngressClass", "Ingress classes"),
                ("networking.k8s.io", "NetworkPolicy", "Network policies"),
            ],
            Section::Storage => &[
                ("", "PersistentVolumeClaim", "Volume claims"),
                ("", "PersistentVolume", "Volumes"),
                ("storage.k8s.io", "StorageClass", "Storage classes"),
            ],
            Section::Namespaces => &[("", "Namespace", "Namespaces")],
            Section::Events => &[("", "Event", "Events")],
            Section::AccessControl => &[
                ("", "ServiceAccount", "Service accounts"),
                (RBAC, "Role", "Roles"),
                (RBAC, "ClusterRole", "Cluster roles"),
                (RBAC, "RoleBinding", "Role bindings"),
                (RBAC, "ClusterRoleBinding", "Cluster role bindings"),
            ],
            _ => &[],
        }
    }

    /// The kinds this section offers in a cluster that serves `catalog`,
    /// as groups of `(label, kind)`. The fixed sections have one unnamed
    /// group with the kinds the cluster actually serves. Custom Resources
    /// has one group per API group, and a last one for the built-in kinds
    /// no other section lists, so every kind can be reached.
    pub fn kinds(self, catalog: &ApiCatalog) -> Vec<KindGroup> {
        if self != Section::CustomResources {
            let kinds: Vec<(String, ResourceKind)> = self
                .builtin_kinds()
                .iter()
                .filter_map(|(group, kind, label)| Some((label.to_string(), catalog.find(group, kind)?.clone())))
                .collect();
            return if kinds.is_empty() { Vec::new() } else { vec![KindGroup { title: String::new(), kinds }] };
        }
        let mut groups: Vec<KindGroup> = Vec::new();
        for kind in catalog.custom() {
            match groups.last_mut() {
                Some(group) if group.title == kind.group => group.kinds.push((kind.kind.clone(), kind.clone())),
                _ => {
                    groups.push(KindGroup { title: kind.group.clone(), kinds: vec![(kind.kind.clone(), kind.clone())] })
                }
            }
        }
        let listed = |kind: &ResourceKind| {
            Section::ALL.iter().any(|s| s.builtin_kinds().iter().any(|(group, name, _)| kind.is(group, name)))
        };
        let mut other: Vec<(String, ResourceKind)> = catalog
            .kinds()
            .iter()
            .filter(|kind| !kind.custom && !listed(kind))
            .map(|kind| (kind.kind.clone(), kind.clone()))
            .collect();
        other.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.group.cmp(&b.1.group)));
        if !other.is_empty() {
            groups.push(KindGroup { title: OTHER_KINDS.to_string(), kinds: other });
        }
        groups
    }
}

/// What several objects of a kind are called: the label the left menu
/// gives the kind ("Volume claims"), or the kind itself for one no
/// section lists.
pub fn kind_label(kind: &ResourceKind) -> &str {
    let listed = Section::ALL.iter().flat_map(|section| section.builtin_kinds());
    listed.into_iter().find(|(group, name, _)| kind.is(group, name)).map_or(kind.kind.as_str(), |(_, _, label)| label)
}

/// The title of the group of built-in kinds no section lists.
pub const OTHER_KINDS: &str = "Other built-in kinds";

/// Some kinds of a section under one heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindGroup {
    /// Empty for the single group of a fixed section.
    pub title: String,
    /// `(label, kind)`.
    pub kinds: Vec<(String, ResourceKind)>,
}
