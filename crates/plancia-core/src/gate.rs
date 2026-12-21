//! The gate every change to a cluster passes: open, or shut for a
//! cluster the user made read-only.
//!
//! A cluster that is read-only in Plancia's settings shows no way to
//! change it, but a button can be missed. So whatever writes asks the
//! gate first, in the code that sends the write and not in the view:
//! [`ClusterSession::operate`], [`ClusterSession::patch`],
//! [`ClusterSession::apply_yaml`], [`ClusterSession::shell`],
//! [`ClusterSession::upload`] and [`ClusterSession::start_node_shell`] here, the
//! `helm` commands of `plancia-helm`, and the application where it starts
//! a run of an automation or a shell. [`Gate::allow`] is the one place
//! that says no.
//!
//! Reading is never asked about: lists, logs, metrics, port-forwards,
//! and the listing and copying out of a container's files go on as they
//! are.
//!
//! One kind of request is neither: an access review (`access`). The API
//! takes it as a `create`, but it is a question: the server answers
//! whether someone may do something and keeps nothing. Those requests
//! pass [`Gate::allow_review`], which lets them through on a read-only
//! cluster too, so that the exception is written down here and visible
//! where they are sent, rather than a write that quietly skips the gate.
//!
//! [`ClusterSession::operate`]: crate::ClusterSession::operate
//! [`ClusterSession::patch`]: crate::ClusterSession::patch
//! [`ClusterSession::apply_yaml`]: crate::ClusterSession::apply_yaml
//! [`ClusterSession::shell`]: crate::ClusterSession::shell
//! [`ClusterSession::upload`]: crate::ClusterSession::upload
//! [`ClusterSession::start_node_shell`]: crate::ClusterSession::start_node_shell

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::session::SessionError;

/// Whether a cluster may be changed. Clones share the answer, so the one
/// kept by a tab and the one inside its session change together, also
/// while requests are on their way.
#[derive(Debug, Clone, Default)]
pub struct Gate {
    read_only: Arc<AtomicBool>,
}

impl Gate {
    /// Shut the gate, or open it again.
    pub fn set_read_only(&self, read_only: bool) {
        self.read_only.store(read_only, Ordering::Relaxed);
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only.load(Ordering::Relaxed)
    }

    /// Ask before a write. `action` says what it would do, for the
    /// refusal: "delete Pod shop/web-0".
    pub fn allow(&self, action: &str) -> Result<(), SessionError> {
        if self.is_read_only() { Err(SessionError::ReadOnly { action: action.to_string() }) } else { Ok(()) }
    }

    /// Ask before an access review: a SubjectAccessReview, a
    /// SelfSubjectAccessReview, a SelfSubjectRulesReview or a
    /// SelfSubjectReview. This is the one exception to "every `create`
    /// asks [`Gate::allow`]": such a request is sent with that verb, but
    /// the server stores nothing and changes nothing, it only answers.
    /// So it is allowed whether the cluster is read-only or not.
    ///
    /// Only those four kinds may be sent behind this. Anything that
    /// leaves something behind in the cluster asks [`Gate::allow`].
    pub fn allow_review(&self, _question: &str) -> Result<(), SessionError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shut_gate_refuses_and_says_what_it_refused() {
        let gate = Gate::default();
        assert_eq!(gate.allow("delete Pod shop/web-0"), Ok(()));
        // The clone inside a session follows the one the tab keeps.
        let inside = gate.clone();
        gate.set_read_only(true);
        let refused = inside.allow("delete Pod shop/web-0").unwrap_err();
        assert_eq!(refused, SessionError::ReadOnly { action: "delete Pod shop/web-0".into() });
        assert_eq!(
            refused.to_string(),
            "could not delete Pod shop/web-0: this cluster is read-only in Plancia, so nothing was changed"
        );
        gate.set_read_only(false);
        assert_eq!(inside.allow("delete Pod shop/web-0"), Ok(()));
    }

    #[test]
    fn an_access_review_passes_a_shut_gate() {
        let gate = Gate::default();
        gate.set_read_only(true);
        assert!(gate.allow("delete Pod shop/web-0").is_err());
        // A question to the authorizer changes nothing: it goes through.
        assert_eq!(gate.allow_review("check whether get pods in shop is allowed"), Ok(()));
    }
}
