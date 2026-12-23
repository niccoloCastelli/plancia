//! Kubernetes logic for Plancia. This crate has no GUI dependency: the
//! application crate is the only place it meets `plancia-ui`.
//!
//! - [`kubeconfig`] finds and merges kubeconfig files (`~/.kube/config`,
//!   `KUBECONFIG`) and remembers which file each context came from.
//! - [`kubeconfig_remove`] takes a cluster out of the kubeconfig file it
//!   comes from, the only edit Plancia makes to one.
//! - [`catalog`] turns the merged kubeconfig into a [`Catalog`]: one
//!   [`ClusterEntry`] per context, each with a [`ConnectionState`].
//! - [`session`] holds a [`ClusterSession`]: a connected client for one
//!   context, its server version and its namespaces.
//! - [`discovery`] asks a cluster which kinds it serves ([`ApiCatalog`]).
//! - [`store`] is the [`ResourceStore`]: live lists of any kind as
//!   [`DynamicObject`]s, watched on demand and delivered in batches.
//! - [`view`] describes the list of a kind as data ([`ListView`]): its
//!   columns and how each cell is read from an object.
//! - [`relation`] is the relation graph: which kinds are children of which
//!   and how they find each other, and how pods roll up into their parents.
//! - [`related`] says what is related to one object, for its side panel.
//! - [`flux`], [`certs`], [`gateway`] and [`autoscale`] describe the kinds
//!   of Flux, cert-manager, the Gateway API and the autoscalers (HPA and
//!   KEDA): their columns, their relations and what changes them; [`facts`]
//!   is what the side panel says about one object of such a kind.
//! - [`access`] says what a service account, a user or a group may do:
//!   the rules RBAC grants it, with the role and binding behind each, and
//!   the API server's own answer to one question (an access review).
//! - [`diff`] is the difference between two texts, line by line.
//! - [`exec`] runs a command in a container with a terminal attached.
//! - [`forward`] carries a local port to a port of a pod.
//! - [`files`] lists the files of a container and copies them out and in,
//!   as `kubectl cp` does; [`node_shell`] is the pod of a shell on a node.
//! - [`gate`] is what every change asks first: a cluster the user made
//!   read-only refuses them all in one place.
//! - [`logs`] reads container logs, line by line.
//! - [`metrics`] reads what nodes and pods use from metrics-server, and
//!   [`quantity`] the quantities Kubernetes writes.
//! - [`ops`] is what changes a cluster: delete, scale, restart, cordon,
//!   drain, apply.
//! - [`create`] has the starter templates and sends the documents of a
//!   YAML text to the cluster, whatever their kinds; [`secret`] decodes a
//!   Secret's data and builds the patch that saves an edit of it.
//! - [`status`] works out the state of a cluster from its objects:
//!   capacity, problems, top consumers.
//! - [`traffic`] works out how traffic reaches pods: every Ingress and
//!   route, the Services it sends to, their endpoints, and where that chain
//!   is broken.
//! - [`shell_env`] finds the `PATH` of the user's shell, for the programs
//!   a Plancia started from the desktop starts.
//! - [`slim`] names what the store keeps of the kinds that come in thousands.
//! - [`sort`] puts the rows of any table, and the lines of any tree, in
//!   the order of one of its columns.
//! - [`schema`] reads the fields of a kind from the cluster's OpenAPI
//!   documents, and [`assist`] uses them to check YAML being edited and
//!   to offer the fields that fit at a place.
//! - [`views`] is what a person keeps at hand in a cluster: saved views
//!   (a list as it was arranged, under a name) and pinned objects.
//! - [`object`], [`path`] and [`yaml`] are helpers over dynamic objects:
//!   identity and summary, printer-column paths, YAML rendering.
//!
//! Everything that talks to a cluster is `async` and bounded by a timeout,
//! and errors are worded for people ([`SessionError`]).

pub mod access;
pub mod assist;
pub mod autoscale;
pub mod catalog;
pub mod certs;
pub mod create;
pub mod diff;
pub mod discovery;
pub mod exec;
pub mod facts;
pub mod files;
pub mod flux;
pub mod forward;
pub mod gate;
pub mod gateway;
pub mod kubeconfig;
pub mod kubeconfig_remove;
pub mod logs;
pub mod metrics;
pub mod node_shell;
pub mod object;
pub mod ops;
pub mod path;
pub mod prometheus;
pub mod quantity;
pub mod related;
pub mod relation;
pub mod schema;
pub mod secret;
pub mod session;
pub mod settings;
pub mod shell_env;
pub mod slim;
pub mod sort;
pub mod status;
pub mod store;
pub mod traffic;
pub mod vault;
pub mod view;
pub mod views;
pub mod yaml;

pub use catalog::{Catalog, ClusterEntry, ConnectionState, display_path};
pub use kubeconfig::{LoadWarning, LoadedKubeconfig};
pub use session::{
    ClusterSession, ConnectOptions, NamespaceInfo, NamespacePhase, ObjectEvent, ServerVersion, SessionError,
};
pub use settings::{
    ClusterForwards, ClusterGuard, ClusterNames, ClusterNamespaces, ClusterPins, ClusterViews, ColumnSettings,
    Favourite, HelmKind, HelmLogin, Logins, Settings, ThemeChoice, TitleBar, registry_host,
};

pub use discovery::{ApiCatalog, ResourceKind};
pub use forward::{Forward, SavedForward};
pub use gate::Gate;
pub use kube::api::DynamicObject;
pub use logs::pattern::{Colour, FieldFilter, Highlight, Marker, Pattern, SavedSearch};
pub use logs::{LogLine, LogOptions, Range as LogRange};
pub use metrics::{Metrics, ReadyCheck, Usage};
pub use object::{Condition, ObjKey, Owner, Summary};
pub use ops::Operation;
pub use relation::{ChildIndex, Container, Relation, Rollup};
pub use schema::Schema;
pub use store::{Query, ResourceStore, Scope, StoreOptions, Update, WatchHandle, WatchInfo, WatchStatus};
pub use view::{CellValue, ColumnDef, Level, ListView, PrinterColumn, Size};
pub use views::{Pin, SavedSort, SavedView};
