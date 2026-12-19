//! Which icon stands for what: sections of the sidebar and kinds of
//! resources. The mapping is by icon file name (docs/icons.md), looked up
//! in the one icon table of `plancia-ui`. A name that is not bundled yet
//! gives no icon, and starts giving one when its file and variant are
//! added there, with no change here.

use plancia_ui::Icon;

use crate::section::Section;

/// The file name of the icon of a sidebar section.
pub fn section_icon_name(section: Section) -> &'static str {
    match section {
        Section::Cluster => "layout-dashboard",
        Section::Nodes => "server",
        Section::Workloads => "layers",
        Section::Config => "file-cog",
        Section::Network => "network",
        Section::Storage => "database",
        Section::Namespaces => "square-dashed",
        Section::Events => "activity",
        Section::Helm => "ship-wheel",
        Section::ArgoCd => "refresh-ccw-dot",
        Section::AccessControl => "lock",
        Section::CustomResources => "puzzle",
        Section::Automations => "workflow",
    }
}

pub fn section_icon(section: Section) -> Option<Icon> {
    Icon::by_name(section_icon_name(section))
}

/// The file name of the icon of a kind, for the kinds that have one.
pub fn kind_icon_name(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "Node" => "server",
        "Namespace" => "square-dashed",
        "Event" => "activity",
        "Pod" => "pod",
        "Deployment" => "deployment",
        "ReplicaSet" => "replica-set",
        "StatefulSet" => "stateful-set",
        "DaemonSet" => "daemon-set",
        "Job" => "job",
        "CronJob" => "cron-job",
        "ConfigMap" => "file-cog",
        "Secret" => "key-round",
        "HorizontalPodAutoscaler" => "scaling",
        "ResourceQuota" => "gauge",
        "LimitRange" => "ruler",
        "Service" => "waypoints",
        "Ingress" => "door-open",
        "Endpoints" | "EndpointSlice" => "route",
        "NetworkPolicy" => "shield",
        "PersistentVolumeClaim" => "hard-drive-download",
        "PersistentVolume" => "hard-drive",
        "StorageClass" => "cylinder",
        "ServiceAccount" => "user-round-cog",
        "Role" | "ClusterRole" => "id-card",
        "RoleBinding" | "ClusterRoleBinding" => "link",
        _ => return None,
    })
}

pub fn kind_icon(kind: &str) -> Option<Icon> {
    kind_icon_name(kind).and_then(Icon::by_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workload_kinds_have_their_icons() {
        assert_eq!(kind_icon("Pod"), Some(Icon::Pod));
        assert_eq!(kind_icon("Deployment"), Some(Icon::Deployment));
        assert_eq!(kind_icon("ReplicaSet"), Some(Icon::ReplicaSet));
        assert_eq!(kind_icon("StatefulSet"), Some(Icon::StatefulSet));
        assert_eq!(kind_icon("DaemonSet"), Some(Icon::DaemonSet));
        assert_eq!(kind_icon("Job"), Some(Icon::Job));
        assert_eq!(kind_icon("CronJob"), Some(Icon::CronJob));
        assert_eq!(kind_icon("RoleBinding"), Some(Icon::Link));
        assert_eq!(kind_icon("SomethingCustom"), None);
    }

    #[test]
    fn every_section_names_an_icon() {
        for section in Section::ALL {
            assert!(!section_icon_name(section).is_empty());
        }
        assert_eq!(section_icon(Section::AccessControl), Some(Icon::Lock));
    }
}
