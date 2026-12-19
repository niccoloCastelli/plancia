//! Argo CD integration (milestone M6; a stub until then).
//!
//! Argo CD stores Applications, ApplicationSets and AppProjects as custom
//! resources, so Kubernetes access to the cluster where Argo CD runs is
//! enough. This crate will hold the typed custom resources, the resource
//! tree of an Application, and the sync, refresh, terminate and rollback
//! operations, which work by patching the Application resource.
//!
//! It builds on `plancia-core` for cluster access and has no GUI dependency.

pub use plancia_core as core;
