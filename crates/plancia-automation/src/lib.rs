//! Automations (milestone M7; a stub until then).
//!
//! An automation is a saved, parameterised command recipe that runs against
//! a selected resource. This crate will hold the YAML file format, parameter
//! resolution from the selected resource, the four run modes (local, exec,
//! ephemeral pod, debug container), global and per-cluster scope, and the
//! run history.
//!
//! It builds on `plancia-core` for cluster access and has no GUI dependency.

pub use plancia_core as core;
