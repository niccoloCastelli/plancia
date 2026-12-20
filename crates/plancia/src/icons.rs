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
        // Stand-ins until the design system has icons for the three
        // integrations (docs/icons.md, "Gaps").
        Section::Flux => "refresh-cw",
        Section::CertManager => "shield-check",
        Section::GatewayApi => "door-open",
        Section::Autoscaling => "scaling",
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
        "PodDisruptionBudget" => "shield-check",
        "PriorityClass" => "list-ordered",
        "RuntimeClass" => "cog",
        "Lease" => "timer",
        "MutatingWebhookConfiguration" | "ValidatingWebhookConfiguration" => "webhook",
        "IngressClass" => "signpost",
        // The kinds of the integrations. All but the autoscalers' are
        // stand-ins from the set, until theirs are designed
        // (docs/icons.md, "Gaps").
        "ScaledObject" | "ScaledJob" => "scaling",
        "TriggerAuthentication" | "ClusterTriggerAuthentication" => "key-round",
        "Kustomization" => "layers",
        "HelmRelease" => "ship-wheel",
        "GitRepository" | "OCIRepository" | "HelmRepository" | "HelmChart" | "Bucket" => "package",
        "ImageRepository" | "ImagePolicy" | "ImageUpdateAutomation" => "package",
        "Alert" => "triangle-alert",
        "Provider" => "plug",
        "Receiver" => "webhook",
        "Certificate" => "shield-check",
        "CertificateRequest" => "id-card",
        "Order" => "list-ordered",
        "Challenge" => "circle-help",
        "Issuer" | "ClusterIssuer" => "key-round",
        "GatewayClass" => "signpost",
        "Gateway" => "door-open",
        "HTTPRoute" | "GRPCRoute" | "TCPRoute" | "TLSRoute" | "UDPRoute" => "route",
        "ReferenceGrant" => "link",
        _ => return None,
    })
}

/// The file names of the icons of menu rows and other actions.
pub mod action {
    pub const RELOAD: &str = "refresh-cw";
    pub const SETTINGS: &str = "settings";
    pub const CONNECT: &str = "plug-zap";
    pub const DISCONNECT: &str = "unplug";
    pub const FAVOURITE: &str = "star";
    pub const THEME_SYSTEM: &str = "monitor";
    pub const THEME_LIGHT: &str = "sun";
    pub const THEME_DARK: &str = "moon";
    pub const IMPORT: &str = "import";
    pub const QUIT: &str = "log-out";
    pub const ABOUT: &str = "info";
    /// The Clusters entry of the View menu.
    pub const CATALOG: &str = "boxes";
    pub const ZOOM_IN: &str = "zoom-in";
    pub const ZOOM_OUT: &str = "zoom-out";
    pub const ZOOM_RESET: &str = "zoom-reset";
}

/// The icon with this file name, if it is bundled.
pub fn named(name: &str) -> Option<Icon> {
    Icon::by_name(name)
}

/// The icon of a kind by name alone; `None` for a kind without its own.
pub fn kind_icon(kind: &str) -> Option<Icon> {
    kind_icon_name(kind).and_then(Icon::by_name)
}

/// The file name of the icon of a part of an object: a listener of a
/// Gateway. A stand-in until the design system has one.
pub const PART: &str = "plug";

/// The icon of any kind: its own, or the generic one for a custom
/// resource kind or for a built-in kind without one.
pub fn icon_of(kind: &str, custom: bool) -> Option<Icon> {
    kind_icon(kind).or_else(|| Icon::by_name(if custom { "component" } else { "box" }))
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
        assert_eq!(kind_icon("Lease"), Some(Icon::Timer));
        assert_eq!(kind_icon("ValidatingWebhookConfiguration"), Some(Icon::Webhook));
        // Every kind gets an icon: its own, or the generic one.
        assert_eq!(icon_of("Pod", false), Some(Icon::Pod));
        assert_eq!(icon_of("Widget", true), Some(Icon::Component));
        assert_eq!(icon_of("ComponentStatus", false), Some(Icon::Box));
    }

    #[test]
    fn every_section_names_an_icon() {
        for section in Section::ALL {
            assert!(section_icon(section).is_some(), "{section:?}");
            for (_, kind, _) in section.builtin_kinds() {
                assert!(kind_icon(kind).is_some(), "{kind} has no icon of its own");
            }
        }
        for name in [action::RELOAD, action::SETTINGS, action::CONNECT, action::DISCONNECT, action::FAVOURITE] {
            assert!(named(name).is_some(), "{name}");
        }
        for name in [action::IMPORT, action::QUIT, action::ABOUT, action::CATALOG] {
            assert!(named(name).is_some(), "{name}");
        }
        assert_eq!(section_icon(Section::AccessControl), Some(Icon::Lock));
    }
}
