//! Creating resources from YAML and saving a Secret's values against a
//! real cluster. These run only when `PLANCIA_LIVE_CONTEXT` names a
//! context of the kubeconfig in use, and they change that cluster: point
//! them at a throwaway one (k3s in a container, kind, minikube). They
//! make a namespace `plancia-create-live` and remove it at the end.

use plancia_core::create::{self, Change};
use plancia_core::{Catalog, ClusterSession, ConnectOptions, ObjKey, Operation, SessionError, secret};

async fn session() -> Option<ClusterSession> {
    let context = std::env::var("PLANCIA_LIVE_CONTEXT").ok()?;
    Some(ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect"))
}

const TEXT: &str = "apiVersion: v1
kind: Namespace
metadata:
  name: plancia-create-live
---
apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata:
  name: gadgets.plancia-live.test
spec:
  group: plancia-live.test
  scope: Namespaced
  names: {plural: gadgets, singular: gadget, kind: Gadget}
  versions:
    - name: v1
      served: true
      storage: true
      schema:
        openAPIV3Schema:
          type: object
          properties:
            spec:
              type: object
              properties:
                size: {type: integer}
---
apiVersion: v1
kind: ConfigMap
metadata:
  name: flags
  namespace: plancia-create-live
data:
  beta: \"on\"
---
apiVersion: v1
kind: Secret
metadata:
  name: db
  namespace: plancia-create-live
type: Opaque
stringData:
  password: \"first\\n\"
data:
  key: /+8=
---
apiVersion: plancia-live.test/v1
kind: Gadget
metadata:
  name: gear
  namespace: plancia-create-live
spec:
  size: 3
---
apiVersion: v1
kind: ConfigMap
metadata:
  name: Not_A_Name
  namespace: plancia-create-live
";

#[tokio::test]
async fn live_documents_are_checked_applied_and_a_secret_is_edited() {
    let Some(session) = session().await else { return };
    let catalog = session.discover().await.unwrap();
    let documents = create::documents(TEXT);
    assert_eq!(documents.len(), 6);
    let manifest = |at: usize| documents[at].manifest.as_ref().unwrap();

    // The dry run of the namespace is accepted and stores nothing.
    let checked = session.apply_manifest(&catalog, manifest(0), "default", true).await.unwrap();
    assert_eq!(checked.change, Change::Accepted { exists: false });
    let namespaces = catalog.find("", "Namespace").unwrap().clone();
    let namespace = ObjKey::new(None, "plancia-create-live");
    assert!(matches!(session.fetch(&namespaces, &namespace).await, Err(SessionError::Api { code: 404, .. })));

    // Applied in order: the namespace, the definition, what goes in them.
    for at in 0..4 {
        let applied = session.apply_manifest(&catalog, manifest(at), "default", false).await.unwrap();
        assert_eq!(applied.change, Change::Created, "{}", manifest(at).title());
    }
    // The custom kind was not in the catalog read before its definition:
    // it is looked for again, once the server has it.
    let mut gadget = None;
    for _ in 0..40 {
        match session.apply_manifest(&catalog, manifest(4), "default", false).await {
            Ok(applied) => {
                gadget = Some(applied);
                break;
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
        }
    }
    let gadget = gadget.expect("the custom object is created");
    assert_eq!((gadget.change, gadget.kind.plural.as_str()), (Change::Created, "gadgets"));
    // What the server refuses says why, in its own words.
    let refused = session.apply_manifest(&catalog, manifest(5), "default", false).await.unwrap_err();
    assert!(matches!(&refused, SessionError::Api { code: 422, .. }), "{refused:?}");
    assert!(refused.to_string().contains("Not_A_Name"), "{refused}");

    // Applied again: unchanged. Changed in the text: updated.
    let again = session.apply_manifest(&catalog, manifest(2), "default", false).await.unwrap();
    assert_eq!(again.change, Change::Unchanged);
    let changed = create::documents(&TEXT.replace("beta: \"on\"", "beta: \"off\""));
    let updated =
        session.apply_manifest(&catalog, changed[2].manifest.as_ref().unwrap(), "default", false).await.unwrap();
    assert_eq!(updated.change, Change::Updated);
    let dry = session.apply_manifest(&catalog, manifest(2), "default", true).await.unwrap();
    assert_eq!(dry.change, Change::Accepted { exists: true });

    // The Secret: decoded, edited, saved by what changed.
    let secrets = catalog.find("", "Secret").unwrap().clone();
    let db = ObjKey::new(Some("plancia-create-live"), "db");
    let read = session.fetch(&secrets, &db).await.unwrap();
    let entries = secret::entries(&read);
    let value = |key: &str| entries.iter().find(|(name, _)| name == key).unwrap().1.clone();
    assert_eq!(value("password"), secret::Value::Text("first\n".into()));
    assert_eq!(value("key"), secret::Value::Binary(vec![0xff, 0xef]));
    let wanted = vec![
        ("password".to_string(), b"second".to_vec()),
        ("ca.key".to_string(), vec![0xff, 0xef]),
        ("token".to_string(), "t\u{f6}ken\n".as_bytes().to_vec()),
    ];
    let sealed = secret::patch(&read, &wanted).unwrap().unwrap();
    session.patch(&secrets, &db, sealed.patch(), "save Secret db").await.unwrap();
    let saved = session.fetch(&secrets, &db).await.unwrap();
    let mut after = secret::entries(&saved);
    after.sort_by(|a, b| a.0.cmp(&b.0));
    let after: Vec<(&str, &[u8])> = after.iter().map(|(key, value)| (key.as_str(), value.bytes())).collect();
    assert_eq!(after, [("ca.key", &[0xff, 0xef][..]), ("password", b"second"), ("token", "t\u{f6}ken\n".as_bytes())]);
    // An edit that started from the version before is refused by the
    // real server too, and changes nothing.
    let stale = secret::patch(&read, &[("password".to_string(), b"mine".to_vec())]).unwrap().unwrap();
    let refused = session.patch(&secrets, &db, stale.patch(), "save Secret db").await.unwrap_err();
    assert!(matches!(&refused, SessionError::Api { code: 409, .. }), "{refused:?}");
    assert_eq!(secret::entries(&session.fetch(&secrets, &db).await.unwrap()).len(), 3);

    // Leave nothing behind.
    session.operate(&Operation::Delete, &namespaces, &namespace).await.unwrap();
    let definitions = catalog.find("apiextensions.k8s.io", "CustomResourceDefinition").unwrap().clone();
    session.operate(&Operation::Delete, &definitions, &ObjKey::new(None, "gadgets.plancia-live.test")).await.unwrap();
}
