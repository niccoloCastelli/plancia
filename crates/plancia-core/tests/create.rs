//! Creating resources from YAML and saving a Secret's data, against the
//! fake API server.

#[path = "support/fake_apiserver.rs"]
mod fake_apiserver;

use fake_apiserver::{Behaviour, CONTEXT, FakeApiServer, widget_crd};
use plancia_core::create::{self, Change};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, Gate, ObjKey, SessionError, secret};
use serde_json::json;

async fn connect(server: &FakeApiServer) -> ClusterSession {
    let catalog = Catalog::from_paths(&[server.kubeconfig()]);
    ClusterSession::connect(&catalog, CONTEXT, ConnectOptions::default()).await.unwrap()
}

fn cluster() -> Behaviour {
    Behaviour::with_namespaces(&[("shop", "Active")])
        .writable()
        .with_object("customresourcedefinitions", widget_crd())
        .with_object(
            "configmaps",
            json!({"metadata": {"name": "settings", "namespace": "shop"}, "data": {"mode": "slow"}}),
        )
        .with_object(
            "secrets",
            json!({"metadata": {"name": "db", "namespace": "shop"}, "type": "Opaque",
                "data": {"password": "c2VjcmV0", "key": "/+8="}}),
        )
}

/// The writes the fake server was asked for.
fn writes(server: &FakeApiServer) -> Vec<String> {
    server.requests().into_iter().filter(|request| !request.starts_with("GET ")).collect()
}

const TEXT: &str = "apiVersion: v1
kind: ConfigMap
metadata:
  name: flags
data:
  beta: \"on\"
---
apiVersion: v1
kind: ConfigMap
metadata:
  name: settings
  namespace: shop
data:
  mode: fast
---
apiVersion: example.test/v1
kind: Widget
metadata:
  name: gear
  namespace: shop
spec:
  size: 3
---
apiVersion: nowhere.test/v1
kind: Thing
metadata:
  name: lost
";

#[tokio::test]
async fn each_document_is_checked_then_created_or_updated_whatever_its_kind() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let documents = create::documents(TEXT);
    assert_eq!(documents.len(), 4);
    let manifest = |at: usize| documents[at].manifest.as_ref().unwrap();

    // A dry run says what would happen and stores nothing.
    let checked = session.apply_manifest(&catalog, manifest(0), "shop", true).await.unwrap();
    assert_eq!(checked.change, Change::Accepted { exists: false });
    assert_eq!(checked.key, ObjKey::new(Some("shop"), "flags"), "without a namespace it goes to the one given");
    let checked = session.apply_manifest(&catalog, manifest(1), "other", true).await.unwrap();
    assert_eq!(checked.change, Change::Accepted { exists: true });
    assert!(server.object("configmaps", Some("shop"), "flags").is_none());
    assert_eq!(server.object("configmaps", Some("shop"), "settings").unwrap()["data"]["mode"], "slow");
    assert!(writes(&server).iter().all(|request| request.contains("dryRun=All")), "{:?}", writes(&server));

    // Applied: one is created, one updated, a custom kind goes the same way.
    let created = session.apply_manifest(&catalog, manifest(0), "shop", false).await.unwrap();
    assert_eq!((created.change, created.kind.kind.as_str()), (Change::Created, "ConfigMap"));
    assert_eq!(server.object("configmaps", Some("shop"), "flags").unwrap()["data"]["beta"], "on");
    let updated = session.apply_manifest(&catalog, manifest(1), "other", false).await.unwrap();
    assert_eq!(updated.change, Change::Updated);
    assert_eq!(updated.key, ObjKey::new(Some("shop"), "settings"), "its own namespace wins");
    assert_eq!(server.object("configmaps", Some("shop"), "settings").unwrap()["data"]["mode"], "fast");
    let widget = session.apply_manifest(&catalog, manifest(2), "shop", false).await.unwrap();
    assert_eq!((widget.change, widget.kind.plural.as_str(), widget.kind.custom), (Change::Created, "widgets", true));
    assert_eq!(server.object("widgets", Some("shop"), "gear").unwrap()["spec"]["size"], 3);
    // Sent again, nothing changes and it says so.
    let again = session.apply_manifest(&catalog, manifest(1), "other", false).await.unwrap();
    assert_eq!(again.change, Change::Unchanged);
    // It is a server-side apply under Plancia's name.
    let applies = writes(&server);
    assert!(
        applies.iter().any(|request| request.starts_with("PATCH ") && request.contains("fieldManager=plancia")),
        "{applies:?}"
    );

    // A kind the cluster does not serve is looked for once more, then
    // said in words.
    let lost = session.apply_manifest(&catalog, manifest(3), "shop", false).await.unwrap_err();
    assert_eq!(lost.to_string(), "could not apply Thing lost: this cluster serves no kind Thing in nowhere.test/v1");
}

#[tokio::test]
async fn a_cluster_scoped_kind_takes_no_namespace_and_a_generated_name_is_created() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let text = "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: team\n  namespace: ignored\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  generateName: run-\n  namespace: shop\n";
    let documents = create::documents(text);
    let namespace = session.apply_manifest(&catalog, documents[0].manifest.as_ref().unwrap(), "shop", false).await;
    let namespace = namespace.unwrap();
    assert_eq!((namespace.change, namespace.key), (Change::Created, ObjKey::new(None, "team")));
    assert!(server.object("namespaces", None, "team").is_some());
    let generated =
        session.apply_manifest(&catalog, documents[1].manifest.as_ref().unwrap(), "shop", false).await.unwrap();
    assert_eq!(generated.change, Change::Created);
    assert!(writes(&server).iter().any(|request| request.starts_with("POST ")), "{:?}", writes(&server));
}

#[tokio::test]
async fn a_read_only_cluster_is_checked_but_never_written() {
    let server = FakeApiServer::start(cluster()).await;
    let gate = Gate::default();
    gate.set_read_only(true);
    let session = connect(&server).await.behind(gate);
    let catalog = session.discover().await.unwrap();
    let documents = create::documents(TEXT);
    let manifest = documents[0].manifest.as_ref().unwrap();
    // The server's dry run stores nothing: it is still answered.
    assert!(session.apply_manifest(&catalog, manifest, "shop", true).await.is_ok());
    let refused = session.apply_manifest(&catalog, manifest, "shop", false).await.unwrap_err();
    assert_eq!(refused, SessionError::ReadOnly { action: "apply ConfigMap flags".into() });
    assert!(server.object("configmaps", Some("shop"), "flags").is_none());
    assert!(writes(&server).iter().all(|request| request.contains("dryRun")), "{:?}", writes(&server));
    // Nor is a Secret saved.
    let secrets = catalog.find("", "Secret").unwrap().clone();
    let db = ObjKey::new(Some("shop"), "db");
    let object = session.fetch(&secrets, &db).await.unwrap();
    let sealed = secret::patch(&object, &[("password".to_string(), b"new".to_vec())]).unwrap().unwrap();
    let refused = session.patch(&secrets, &db, sealed.patch(), "save Secret shop/db").await.unwrap_err();
    assert!(matches!(refused, SessionError::ReadOnly { .. }), "{refused:?}");
    assert_eq!(server.object("secrets", Some("shop"), "db").unwrap()["data"]["password"], "c2VjcmV0");
}

#[tokio::test]
async fn a_secret_is_saved_by_what_changed_and_a_stale_edit_is_refused() {
    let server = FakeApiServer::start(cluster()).await;
    let session = connect(&server).await;
    let catalog = session.discover().await.unwrap();
    let secrets = catalog.find("", "Secret").unwrap().clone();
    let db = ObjKey::new(Some("shop"), "db");
    let held = || server.object("secrets", Some("shop"), "db").unwrap()["data"].clone();

    let read = session.fetch(&secrets, &db).await.unwrap();
    let entries = secret::entries(&read);
    assert_eq!(entries[0], ("password".to_string(), secret::Value::Text("secret".into())));
    assert!(entries[1].1.is_binary());
    // The password changes, a token is added, the binary key is renamed.
    let wanted = vec![
        ("password".to_string(), b"new\n".to_vec()),
        ("cert".to_string(), entries[1].1.bytes().to_vec()),
        ("token".to_string(), b"t-1".to_vec()),
    ];
    let sealed = secret::patch(&read, &wanted).unwrap().unwrap();
    let saved = session.patch(&secrets, &db, sealed.patch(), "save Secret shop/db").await.unwrap();
    assert_eq!(held(), json!({"password": "bmV3Cg==", "cert": "/+8=", "token": "dC0x"}));
    assert_eq!(saved.data["type"], "Opaque", "the rest of the Secret is as it was");

    // An edit that started from the old version is refused, not merged.
    let stale = secret::patch(&read, &[("password".to_string(), b"mine".to_vec())]).unwrap().unwrap();
    let refused = session.patch(&secrets, &db, stale.patch(), "save Secret shop/db").await.unwrap_err();
    assert!(matches!(&refused, SessionError::Api { code: 409, .. }), "{refused:?}");
    assert_eq!(held()["password"], "bmV3Cg==");
}
