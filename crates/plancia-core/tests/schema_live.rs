//! The schemas of a real cluster against its own objects. Runs only when
//! `PLANCIA_SCHEMA_CONTEXT` names a context of the kubeconfig in use. It
//! only reads: the OpenAPI documents, and a few objects of every kind
//! (Secrets left out).
//!
//! What the cluster stores must pass its own schema: every finding here
//! is a false alarm of the editor.

use kube::api::{Api, ApiResource, DynamicObject, ListParams};
use kube::core::GroupVersionKind;
use plancia_core::schema::Step;
use plancia_core::{Catalog, ClusterSession, ConnectOptions, assist, yaml};

#[tokio::test]
async fn what_a_cluster_stores_passes_its_own_schema() {
    let Ok(context) = std::env::var("PLANCIA_SCHEMA_CONTEXT") else { return };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let kinds = session.discover().await.expect("the kinds");
    let (mut with_schema, mut objects, mut alarms) = (0, 0, Vec::new());
    for kind in kinds.kinds().iter().filter(|kind| kind.kind != "Secret") {
        let Some(schema) = session.schema(kind).await.unwrap_or_else(|err| panic!("{}: {err}", kind.id())) else {
            println!("no schema for {}", kind.id());
            continue;
        };
        with_schema += 1;
        assert!(schema.at(&[Step::Key("metadata".to_string())]).is_some(), "{}", kind.id());
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk(&kind.group, &kind.version, &kind.kind),
            &kind.plural,
        );
        let api: Api<DynamicObject> = Api::all_with(session.client().clone(), &resource);
        let Ok(list) = api.list(&ListParams::default().limit(3)).await else { continue };
        for object in list.items {
            objects += 1;
            let text = yaml::to_yaml_whole(&object);
            for finding in assist::check(&text, Some(&schema)) {
                let line = text.lines().nth(finding.line).unwrap_or_default().trim().to_string();
                // Values are left out: they may be anything.
                let key = line.split(':').next().unwrap_or_default().to_string();
                alarms.push(format!("{} line {} ({key}): {}", kind.id(), finding.line + 1, finding.message));
            }
        }
    }
    println!("{with_schema} of {} kinds have a schema; {objects} objects read", kinds.len());
    assert!(with_schema > 20 && objects > 20, "too little was read to say anything");
    assert!(alarms.is_empty(), "{} false alarms:\n{}", alarms.len(), alarms.join("\n"));
}
