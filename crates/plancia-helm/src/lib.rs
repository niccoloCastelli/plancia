//! Helm integration (milestone M5; a stub until then).
//!
//! Helm keeps each release revision as a Secret of type
//! `helm.sh/release.v1`. This crate will decode those Secrets directly, so
//! reading needs no `helm` binary: release list, revision history, values,
//! rendered manifest, notes and the diff between two revisions. Write
//! actions (rollback, uninstall, upgrade) will call the `helm` CLI when it
//! is installed.
//!
//! It builds on `plancia-core` for cluster access and has no GUI dependency.

pub use plancia_core as core;
