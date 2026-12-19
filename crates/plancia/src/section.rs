//! The sidebar sections of a cluster tab, in the OpenLens grouping.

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
}

impl Section {
    pub const ALL: [Section; 13] = [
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
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Cluster => "Cluster",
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
        }
    }

    /// For a section that is not built yet: the roadmap milestone that
    /// brings it (docs/spec.md, "Development steps"). `None` once it exists.
    pub fn planned(self) -> Option<&'static str> {
        match self {
            Section::Cluster | Section::Namespaces => None,
            Section::Nodes
            | Section::Workloads
            | Section::Config
            | Section::Network
            | Section::Storage
            | Section::AccessControl
            | Section::CustomResources => Some("M1, the resource engine"),
            Section::Events => Some("M3, operations"),
            Section::Helm => Some("M5, Helm"),
            Section::ArgoCd => Some("M6, Argo CD"),
            Section::Automations => Some("M7, automations"),
        }
    }
}
