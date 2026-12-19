//! Kubernetes logic for Plancia. This crate has no GUI dependency: the
//! application crate is the only place it meets `plancia-ui`.
//!
//! - [`kubeconfig`] finds and merges kubeconfig files (`~/.kube/config`,
//!   `KUBECONFIG`) and remembers which file each context came from.
//! - [`catalog`] turns the merged kubeconfig into a [`Catalog`]: one
//!   [`ClusterEntry`] per context, each with a [`ConnectionState`].
//! - [`session`] holds a [`ClusterSession`]: a connected client for one
//!   context, its server version and its namespaces.
//!
//! Everything that talks to a cluster is `async` and bounded by a timeout,
//! and errors are worded for people ([`SessionError`]).

pub mod catalog;
pub mod kubeconfig;
pub mod session;

pub use catalog::{Catalog, ClusterEntry, ConnectionState, display_path};
pub use kubeconfig::{LoadWarning, LoadedKubeconfig};
pub use session::{ClusterSession, ConnectOptions, NamespaceInfo, NamespacePhase, ServerVersion, SessionError};
