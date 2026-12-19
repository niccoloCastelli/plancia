//! Kubernetes logic for Plancia. This crate has no GUI dependency: the
//! application crate is the only place it meets `plancia-ui`.
//!
//! - [`kubeconfig`] finds and merges kubeconfig files (`~/.kube/config`,
//!   `KUBECONFIG`) and remembers which file each context came from.
//! - [`catalog`] turns the merged kubeconfig into a [`Catalog`]: one
//!   [`ClusterEntry`] per context, each with a [`ConnectionState`].
//! - [`session`] holds a [`ClusterSession`]: a connected client for one
//!   context, its server version and its namespaces.
//! - [`discovery`] asks a cluster which kinds it serves ([`ApiCatalog`]).
//! - [`store`] is the [`ResourceStore`]: live lists of any kind as
//!   [`DynamicObject`]s, watched on demand and delivered in batches.
//! - [`view`] describes the list of a kind as data ([`ListView`]): its
//!   columns and how each cell is read from an object.
//! - [`object`], [`path`] and [`yaml`] are helpers over dynamic objects:
//!   identity and summary, printer-column paths, YAML rendering.
//!
//! Everything that talks to a cluster is `async` and bounded by a timeout,
//! and errors are worded for people ([`SessionError`]).

pub mod catalog;
pub mod discovery;
pub mod kubeconfig;
pub mod object;
pub mod path;
pub mod session;
pub mod settings;
pub mod store;
pub mod view;
pub mod yaml;

pub use catalog::{Catalog, ClusterEntry, ConnectionState, display_path};
pub use kubeconfig::{LoadWarning, LoadedKubeconfig};
pub use session::{ClusterSession, ConnectOptions, NamespaceInfo, NamespacePhase, ServerVersion, SessionError};
pub use settings::{ClusterNames, Favourite, Settings, ThemeChoice, TitleBar};

pub use discovery::{ApiCatalog, ResourceKind};
pub use kube::api::DynamicObject;
pub use object::{Condition, ObjKey, Owner, Summary};
pub use store::{Query, ResourceStore, Scope, StoreOptions, Update, WatchHandle, WatchInfo, WatchStatus};
pub use view::{CellValue, ColumnDef, Level, ListView, PrinterColumn, Size};
