//! The three ways of running in a cluster, against a real one. Runs only
//! when `PLANCIA_LIVE_CONTEXT` names a context of the kubeconfig in use.
//! It starts a pod `plancia-live-target` in `default`, runs in it, beside
//! it and in a temporary pod, and removes what it made. Point it at a
//! throwaway cluster that can pull `busybox:1.36`. A second test starts
//! a temporary pod with a service account, an environment and a node of
//! its choice, from a ServiceAccount, a Secret and a ConfigMap it makes
//! (`plancia-live-options`) and removes.

use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, DeleteParams, ListParams, PostParams};
use plancia_automation::{Automation, Target, run};
use plancia_core::{Catalog, ClusterSession, ConnectOptions};

const TARGET: &str = "plancia-live-target";

/// Run a plan to its end: what it wrote and its exit code.
async fn finish(client: &kube::Client, plan: &plancia_automation::Plan) -> (String, i32) {
    let mut remote = run::open(client, plan, &|_| {}).await.expect("the run starts");
    let mut written = Vec::new();
    while let Some(bytes) = remote.output.recv().await {
        written.extend(bytes);
    }
    let code = remote.finish().await.expect("an exit code");
    (String::from_utf8_lossy(&written).into_owned(), code)
}

#[tokio::test]
async fn live_commands_run_in_a_container_a_temporary_pod_and_a_debug_container() {
    let Ok(context) = std::env::var("PLANCIA_LIVE_CONTEXT") else { return };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let client = session.client();
    let pods: Api<Pod> = Api::namespaced(client.clone(), "default");
    let _ = pods.delete(TARGET, &DeleteParams::default().grace_period(0)).await;
    for _ in 0..60 {
        if pods.get_opt(TARGET).await.expect("a get").is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let manifest = serde_json::json!({
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": TARGET},
        "spec": {"containers": [{"name": "main", "image": "busybox:1.36", "command": ["sleep", "3600"]}]},
    });
    pods.create(&PostParams::default(), &serde_json::from_value(manifest).unwrap()).await.expect("the target pod");
    for _ in 0..240 {
        let phase = pods.get(TARGET).await.unwrap().status.and_then(|status| status.phase);
        if phase.as_deref() == Some("Running") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let target = Target {
        kind: "Pod".into(),
        name: TARGET.into(),
        namespace: Some("default".into()),
        containers: vec!["main".into()],
        ..Target::default()
    };
    let plan = |yaml: &str, target: Option<&Target>| {
        Automation::parse(yaml).expect("an automation").plan(target, &context, &BTreeMap::new()).expect("a plan")
    };

    // In the container: both streams, and the exit code.
    let exec = plan(
        "name: Exec\nappliesTo: [Pod]\nmode: exec\ncommand: 'echo out-$HOSTNAME; echo err >&2; exit 3'\n",
        Some(&target),
    );
    let (written, code) = finish(client, &exec).await;
    assert!(written.contains(&format!("out-{TARGET}")) && written.contains("err"), "{written}");
    assert_eq!(code, 3);

    // In a temporary pod, which is gone afterwards.
    let temporary =
        plan("name: Live temporary\nmode: pod\nimage: busybox:1.36\ncommand: 'echo from-$HOSTNAME; exit 4'\n", None);
    let (written, code) = finish(client, &temporary).await;
    assert!(written.contains("from-plancia-live-temporary-"), "{written}");
    assert_eq!(code, 4);
    let left = pods.list(&ListParams::default().labels("plancia.dev/automation=live-temporary")).await.unwrap();
    assert!(left.items.iter().all(|pod| pod.metadata.deletion_timestamp.is_some()), "the pod is removed");

    // An image that cannot be pulled fails with the reason, and leaves no pod.
    let broken = plan("name: Live broken\nmode: pod\nimage: nope.invalid/none:1\ncommand: [true]\n", None);
    let error = run::open(client, &broken, &|_| {}).await.err().expect("it cannot start");
    assert!(error.contains("cannot start"), "{error}");

    // In a debug container, which sees the processes of the pod's own.
    let debug = plan(
        "name: Debug\nappliesTo: [Pod]\nmode: debug\nimage: busybox:1.36\ncommand: 'ps | grep -c \"sleep 3600\"; exit 5'\n",
        Some(&target),
    );
    let (written, code) = finish(client, &debug).await;
    assert!(written.trim().parse::<u32>().is_ok_and(|count| count >= 1), "{written}");
    assert_eq!(code, 5);

    let _ = pods.delete(TARGET, &DeleteParams::default().grace_period(0)).await;
}

/// A temporary pod with the options of the automation: it runs as the
/// service account, on the node, and sees the variables, those written
/// in the file and those of a Secret and of a ConfigMap.
#[tokio::test]
async fn live_a_temporary_pod_gets_its_service_account_environment_and_node() {
    use k8s_openapi::api::core::v1::{ConfigMap, Node, Secret, ServiceAccount};
    const NAME: &str = "plancia-live-options";
    let Ok(context) = std::env::var("PLANCIA_LIVE_CONTEXT") else { return };
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    let client = session.client();
    let pods: Api<Pod> = Api::namespaced(client.clone(), "default");
    let accounts: Api<ServiceAccount> = Api::namespaced(client.clone(), "default");
    let secrets: Api<Secret> = Api::namespaced(client.clone(), "default");
    let maps: Api<ConfigMap> = Api::namespaced(client.clone(), "default");
    let nodes: Api<Node> = Api::all(client.clone());
    let node = nodes.list(&ListParams::default()).await.unwrap().items[0].metadata.name.clone().unwrap();
    let meta = serde_json::json!({"name": NAME});
    let post = PostParams::default();
    let _ = accounts.delete(NAME, &DeleteParams::default()).await;
    let _ = secrets.delete(NAME, &DeleteParams::default()).await;
    let _ = maps.delete(NAME, &DeleteParams::default()).await;
    fn made<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
        serde_json::from_value(value).unwrap()
    }
    accounts.create(&post, &made(serde_json::json!({"metadata": meta}))).await.expect("the service account");
    let secret = serde_json::json!({"metadata": meta, "stringData": {"password": "s3cret", "TOKEN": "t0ken"}});
    secrets.create(&post, &made(secret)).await.expect("the secret");
    let map = serde_json::json!({"metadata": meta, "data": {"level": "debug", "REGION": "eu"}});
    maps.create(&post, &made(map)).await.expect("the config map");

    let yaml = format!(
        r#"
name: Live options
mode: pod
image: busybox:1.36
params:
  - {{ name: greeting, default: hello }}
command: 'echo "$GREETING|$PORT|$PASSWORD|$LEVEL|$TOKEN|$CFG_REGION|$CFG_level"; sleep 4; exit 6'
pod:
  serviceAccount: {NAME}
  nodeName: {node}
  nodeSelector: {{ kubernetes.io/os: linux }}
  env:
    - {{ name: GREETING, value: "{{{{ params.greeting }}}} {{{{ cluster.context }}}}" }}
    - {{ name: PORT, value: 5432 }}
    - name: PASSWORD
      valueFrom: {{ secretKeyRef: {{ name: {NAME}, key: password }} }}
    - name: LEVEL
      valueFrom: {{ configMapKeyRef: {{ name: {NAME}, key: level }} }}
  envFrom:
    - secretRef: {{ name: {NAME} }}
    - configMapRef: {{ name: {NAME} }}
      prefix: CFG_
"#
    );
    let automation = Automation::parse(&yaml).expect("an automation");
    let values = [("greeting".to_string(), "hello".to_string())].into();
    let plan = automation.plan(None, &context, &values).expect("a plan");
    // While it runs, the pod is looked at: who it runs as, and where.
    let seen = async {
        for _ in 0..240 {
            let found = pods.list(&ListParams::default().labels("plancia.dev/automation=live-options")).await.unwrap();
            let running = found
                .items
                .into_iter()
                .find(|pod| pod.status.as_ref().and_then(|status| status.phase.as_deref()) == Some("Running"));
            if let Some(spec) = running.and_then(|pod| pod.spec) {
                return (spec.service_account_name, spec.node_name, spec.node_selector);
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        panic!("the pod never ran");
    };
    let ((written, code), (account, on, selector)) = tokio::join!(finish(client, &plan), seen);
    assert_eq!(written.trim(), format!("hello {context}|5432|s3cret|debug|t0ken|eu|debug"), "{written}");
    assert_eq!(code, 6);
    assert_eq!((account.as_deref(), on.as_deref()), (Some(NAME), Some(node.as_str())));
    assert_eq!(selector.unwrap()["kubernetes.io/os"], "linux");

    // A Secret that is not there: the pod cannot start, says why, and goes.
    let missing = Automation::parse(
        "name: Live missing\nmode: pod\nimage: busybox:1.36\ncommand: [true]\npod:\n  envFrom:\n    - secretRef: { name: plancia-live-none }\n",
    )
    .unwrap();
    let plan = missing.plan(None, &context, &BTreeMap::new()).unwrap();
    let error = run::open(client, &plan, &|_| {}).await.err().expect("it cannot start");
    assert!(error.contains("plancia-live-none"), "{error}");
    let left = pods.list(&ListParams::default().labels("plancia.dev/automation=live-missing")).await.unwrap();
    assert!(left.items.iter().all(|pod| pod.metadata.deletion_timestamp.is_some()), "the pod is removed");

    // Resources and volumes: the files of the ConfigMap and of the
    // Secret are where the automation says, an empty folder can be
    // written to, and the container has its limit.
    let yaml = format!(
        r#"
name: Live volumes
mode: pod
image: busybox:1.36
command: 'cat /etc/app/level /etc/keys/password; echo; touch /scratch/x && ls /scratch; touch /etc/app/x 2>/dev/null || echo read-only; ls /host | head -n 1; sleep 4'
pod:
  resources:
    requests: {{ cpu: 10m, memory: 16Mi }}
    limits: {{ memory: 64Mi }}
  volumes:
    - {{ name: settings, mountPath: /etc/app, readOnly: true, configMap: {NAME} }}
    - {{ mountPath: /etc/keys, secret: {NAME} }}
    - {{ mountPath: /scratch, emptyDir: true }}
    - {{ mountPath: /host, hostPath: /etc/rancher, readOnly: true }}
"#
    );
    let plan = Automation::parse(&yaml).expect("an automation").plan(None, &context, &BTreeMap::new()).unwrap();
    let seen = async {
        for _ in 0..240 {
            let found = pods.list(&ListParams::default().labels("plancia.dev/automation=live-volumes")).await.unwrap();
            let running = found
                .items
                .into_iter()
                .find(|pod| pod.status.as_ref().and_then(|status| status.phase.as_deref()) == Some("Running"));
            if let Some(spec) = running.and_then(|pod| pod.spec) {
                return spec.containers[0].resources.clone().unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        panic!("the pod never ran");
    };
    let ((written, code), resources) = tokio::join!(finish(client, &plan), seen);
    let lines: Vec<&str> = written.lines().map(str::trim).collect();
    assert_eq!(lines[..3], ["debugs3cret", "x", "read-only"], "{written}");
    assert!(!lines[3].is_empty(), "the node's folder is there: {written}");
    assert_eq!(code, 0);
    assert_eq!(resources.limits.unwrap()["memory"].0, "64Mi");
    assert_eq!(resources.requests.unwrap()["cpu"].0, "10m");

    // A debug container gets its environment, from the file and from
    // the Secret and the ConfigMap.
    const HOST: &str = "plancia-live-debugged";
    let _ = pods.delete(HOST, &DeleteParams::default().grace_period(0)).await;
    for _ in 0..60 {
        if pods.get_opt(HOST).await.expect("a get").is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let host = serde_json::json!({
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": HOST},
        "spec": {"containers": [{"name": "main", "image": "busybox:1.36", "command": ["sleep", "3600"]}]},
    });
    pods.create(&post, &made(host)).await.expect("the pod to debug");
    for _ in 0..240 {
        let phase = pods.get(HOST).await.unwrap().status.and_then(|status| status.phase);
        if phase.as_deref() == Some("Running") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let yaml = format!(
        r#"
name: Live debug environment
appliesTo: [Pod]
mode: debug
image: busybox:1.36
command: 'echo "$WHO|$PASSWORD|$CFG_REGION"; exit 7'
pod:
  env:
    - {{ name: WHO, value: "{{{{ resource.name }}}}" }}
    - name: PASSWORD
      valueFrom: {{ secretKeyRef: {{ name: {NAME}, key: password }} }}
  envFrom:
    - configMapRef: {{ name: {NAME} }}
      prefix: CFG_
"#
    );
    let target = Target {
        kind: "Pod".into(),
        name: HOST.into(),
        namespace: Some("default".into()),
        containers: vec!["main".into()],
        ..Target::default()
    };
    let plan =
        Automation::parse(&yaml).expect("an automation").plan(Some(&target), &context, &BTreeMap::new()).unwrap();
    let (written, code) = finish(client, &plan).await;
    assert_eq!(written.trim(), format!("{HOST}|s3cret|eu"), "{written}");
    assert_eq!(code, 7);
    let _ = pods.delete(HOST, &DeleteParams::default().grace_period(0)).await;

    let _ = accounts.delete(NAME, &DeleteParams::default()).await;
    let _ = secrets.delete(NAME, &DeleteParams::default()).await;
    let _ = maps.delete(NAME, &DeleteParams::default()).await;
}
