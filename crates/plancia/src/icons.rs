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
        Section::Flux => "waves",
        Section::CertManager => "award",
        Section::GatewayApi => "gateway",
        Section::Autoscaling => "scaling",
        Section::AccessControl => "lock",
        Section::CustomResources => "puzzle",
        Section::Automations => "workflow",
        Section::PortForwards => "cable",
        // Someone, checked: what a subject may do.
        Section::Access => "user-round-check",
        // The view only: the lines of its tree keep the icons of their kinds.
        Section::TrafficPaths => "spline",
    }
}

/// The icon of saved views: of their group in the left menu and of
/// their control in the view header. A bookmark is the thing saved;
/// `save` is the action of saving.
pub fn views() -> Option<Icon> {
    Some(Icon::Bookmark)
}

/// The icon of taking a pin off.
pub fn unpin() -> Option<Icon> {
    Some(Icon::PinOff)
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
        // The kinds of the integrations (docs/icons.md).
        "ScaledObject" | "ScaledJob" => "scaling",
        "TriggerAuthentication" | "ClusterTriggerAuthentication" => "key-square",
        "Kustomization" => "blocks",
        "HelmRelease" => "ship-wheel",
        "GitRepository" => "git-branch",
        "OCIRepository" => "package",
        "HelmRepository" => "library",
        "HelmChart" => "file-stack",
        "Bucket" => "archive",
        "ImageRepository" | "ImagePolicy" | "ImageUpdateAutomation" => "package-search",
        "Alert" => "bell",
        "Provider" => "send",
        "Receiver" => "webhook",
        "Certificate" => "award",
        "CertificateRequest" => "file-badge",
        "Order" => "clipboard-list",
        "Challenge" => "flag",
        "Issuer" | "ClusterIssuer" => "stamp",
        "GatewayClass" => "signpost",
        "Gateway" => "gateway",
        "HTTPRoute" | "GRPCRoute" | "TCPRoute" | "TLSRoute" | "UDPRoute" => "split",
        "ReferenceGrant" => "ticket",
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
    /// The fleet page: the health of every open cluster.
    pub const FLEET: &str = "heart-pulse";
    pub const ZOOM_IN: &str = "zoom-in";
    pub const ZOOM_OUT: &str = "zoom-out";
    pub const ZOOM_RESET: &str = "zoom-reset";
    /// A port-forward: the view, and starting one.
    pub const FORWARD: &str = "cable";
    pub const OPEN_EXTERNALLY: &str = "external-link";
    pub const START: &str = "play";
    pub const STOP: &str = "square";
    pub const COPY: &str = "copy";
    pub const EDIT: &str = "pencil";
    /// Keep something: a port-forward.
    pub const SAVE: &str = "save";
    /// Show what a service account may do, in the Access view.
    pub const CHECK_ACCESS: &str = "user-round-check";
}

/// The icon with this file name, if it is bundled.
pub fn named(name: &str) -> Option<Icon> {
    Icon::by_name(name)
}

/// The icon of a kind by name alone; `None` for a kind without its own.
pub fn kind_icon(kind: &str) -> Option<Icon> {
    kind_icon_name(kind).and_then(Icon::by_name)
}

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
        for name in [action::IMPORT, action::QUIT, action::ABOUT, action::CATALOG, action::FLEET] {
            assert!(named(name).is_some(), "{name}");
        }
        assert_eq!(section_icon(Section::AccessControl), Some(Icon::Lock));
        // The Access view and Check access have an icon of their own,
        // not the shield of a protected cluster.
        assert_eq!(section_icon(Section::Access), Some(Icon::UserRoundCheck));
        assert_eq!(named(action::CHECK_ACCESS), Some(Icon::UserRoundCheck));
        // The integrations have icons of their own.
        assert_eq!(section_icon(Section::Flux), Some(Icon::Waves));
        assert_eq!(section_icon(Section::CertManager), Some(Icon::Award));
        assert_eq!(section_icon(Section::GatewayApi), Some(Icon::Gateway));
        assert_eq!(kind_icon("Gateway"), Some(Icon::Gateway));
        assert_eq!(kind_icon("HTTPRoute"), Some(Icon::Split));
        assert_eq!(kind_icon("Kustomization"), Some(Icon::Blocks));
        assert_eq!(kind_icon("ClusterIssuer"), Some(Icon::Stamp));
    }
}
