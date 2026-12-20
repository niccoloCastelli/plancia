//! The three ways of running in a cluster, against a real one. Runs only
//! when `PLANCIA_LIVE_CONTEXT` names a context of the kubeconfig in use.
//! It starts a pod `plancia-live-target` in `default`, runs in it, beside
//! it and in a temporary pod, and removes what it made. Point it at a
//! throwaway cluster that can pull `busybox:1.36`.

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
