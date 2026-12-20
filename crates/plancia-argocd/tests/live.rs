//! The patches against a real API server that serves Argo CD's Application
//! custom resource (the controller is not needed: the test checks what is
//! written, which is what the controller reads). Runs only when
//! `PLANCIA_LIVE_CONTEXT` names a context of the kubeconfig in use; the
//! cluster must have the CustomResourceDefinition `applications.argoproj.io`
//! and an Application `plancia-live` in `default` with one ConfigMap among
//! its resources, one deployment in its history, and an operation that is
//! running (the server only takes a change of its phase when the rest of
//! the operation state is there). Point it at a throwaway cluster.

use plancia_argocd::{SyncOptions, application, refresh_patch, rollback_patch, sync_patch, terminate_patch};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, ResourceKind};

#[tokio::test]
async fn live_patches_are_kept_by_the_api_server() {
    let Ok(context) = std::env::var("PLANCIA_LIVE_CONTEXT") else { return };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let kind =
        session.discover().await.expect("discovery").find("argoproj.io", "Application").cloned().expect("the kind");
    let key = ObjKey::new(Some("default"), "plancia-live");
    let read = async || application(&session.fetch(&kind, &key).await.expect("the Application"));
    let raw = async || session.fetch(&kind, &key).await.expect("the Application").data;

    let app = read().await;
    assert_eq!((app.project.as_str(), app.history.len()), ("default", 1));

    // A sync of one resource, pruning: the operation is there as written.
    let options = SyncOptions { prune: true, dry_run: false, resources: app.resources.clone() };
    session.patch(&kind, &key, &sync_patch(&options), "sync Application plancia-live").await.expect("sync");
    let operation = raw().await["operation"].clone();
    assert_eq!(operation["initiatedBy"]["username"], "plancia");
    assert_eq!(operation["sync"]["prune"], true);
    assert_eq!(operation["sync"]["resources"][0]["kind"], "ConfigMap");

    session.patch(&kind, &key, &refresh_patch(true), "refresh Application plancia-live").await.expect("refresh");
    let object = session.fetch(&kind, &key).await.unwrap();
    assert_eq!(object.metadata.annotations.unwrap()["argocd.argoproj.io/refresh"], "hard");

    session.patch(&kind, &key, &terminate_patch(), "stop the operation of plancia-live").await.expect("terminate");
    assert_eq!(raw().await["status"]["operationState"]["phase"], "Terminating");

    let back = rollback_patch(&app, app.history[0].id).expect("a rollback");
    session.patch(&kind, &key, &back, "roll back Application plancia-live").await.expect("rollback");
    let synced = raw().await["operation"]["sync"].clone();
    assert_eq!(synced["revision"], "1111111111111111111111111111111111111111");
    assert_eq!(synced["source"]["path"], "deploy");
    // The kind is not known to `ResourceKind::new` users: it came from discovery.
    assert_eq!(kind, ResourceKind { custom: true, ..kind.clone() });
}
