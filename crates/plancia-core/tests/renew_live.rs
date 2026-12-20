//! A renewal against a real cert-manager. Runs only when
//! `PLANCIA_RENEW_CONTEXT` names a context of the kubeconfig in use and
//! `PLANCIA_RENEW` a Certificate as `namespace/name`. It changes that one
//! Certificate: cert-manager issues it again, as after `cmctl renew`.
//!
//! The test asks for the renewal the way the app does and then watches
//! cert-manager take it: the `Issuing` condition with the reason
//! `ManuallyTriggered`, then a new revision that is ready.

use std::time::Duration;

use kube::api::{Api, ApiResource, DynamicObject};
use kube::core::GroupVersionKind;
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, Operation};

#[tokio::test]
async fn live_a_certificate_is_renewed_as_cmctl_does() {
    let (Ok(context), Ok(named)) = (std::env::var("PLANCIA_RENEW_CONTEXT"), std::env::var("PLANCIA_RENEW")) else {
        return;
    };
    let (namespace, name) = named.split_once('/').expect("PLANCIA_RENEW is namespace/name");
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let kinds = session.discover().await.expect("the kinds");
    let kind = kinds.find("cert-manager.io", "Certificate").expect("cert-manager is installed").clone();
    let resource =
        ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(&kind.group, &kind.version, &kind.kind), &kind.plural);
    let api: Api<DynamicObject> = Api::namespaced_with(session.client().clone(), namespace, &resource);
    let read = || async {
        let certificate = api.get(name).await.expect("the certificate");
        let revision = certificate.data.pointer("/status/revision").and_then(|r| r.as_i64()).unwrap_or(0);
        let condition = |kind: &str| {
            let all = certificate.data.pointer("/status/conditions").and_then(|c| c.as_array()).cloned();
            all.into_iter().flatten().find(|c| c["type"] == kind)
        };
        let not_after = certificate.data.pointer("/status/notAfter").and_then(|t| t.as_str()).map(str::to_string);
        (revision, condition("Ready"), condition("Issuing"), not_after)
    };

    let (before, ready, _, ends) = read().await;
    println!("before: revision {before}, ready {:?}, ends {ends:?}", ready.map(|c| c["status"].clone()));
    let key = ObjKey::new(Some(namespace), name);
    let said = session.operate(&Operation::Renew, &kind, &key).await.expect("the renewal is taken");
    println!("asked: {said}");

    // cert-manager takes the condition away once the new certificate is
    // in the Secret, and counts the revision up.
    let mut seen_issuing = false;
    for second in 0..180 {
        let (revision, ready, issuing, ends) = read().await;
        if let Some(issuing) = &issuing {
            if !seen_issuing {
                println!("after {second}s: Issuing {} ({})", issuing["status"], issuing["reason"]);
                assert_eq!(issuing["reason"], "ManuallyTriggered");
            }
            seen_issuing = true;
        }
        let is_ready = ready.is_some_and(|c| c["status"] == "True");
        if revision > before && is_ready && issuing.is_none_or(|c| c["status"] != "True") {
            println!("after {second}s: revision {revision}, ready, ends {ends:?}");
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!(
        "no new revision within three minutes (the Issuing condition was {}seen)",
        if seen_issuing { "" } else { "not " }
    );
}
