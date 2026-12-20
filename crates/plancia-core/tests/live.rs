//! The write operations, logs, exec and port-forward against a real
//! cluster. These run only when `PLANCIA_LIVE_CONTEXT` names a context of
//! the kubeconfig in use, and they change that cluster: point them at a
//! throwaway one (k3s in a container, kind, minikube) that has a
//! Deployment `web` in `default` whose pods serve HTTP on port 8080 from a
//! container `main`, at least two of them, a Service `web` whose port 80
//! leads to that port by its name, a ConfigMap `settings` with
//! `mode: slow`, and a CronJob `tick`.

use std::time::Duration;

use futures::StreamExt;
use plancia_core::{Catalog, ClusterSession, ConnectOptions, LogOptions, ObjKey, Operation, ResourceKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn session() -> Option<ClusterSession> {
    let context = std::env::var("PLANCIA_LIVE_CONTEXT").ok()?;
    Some(ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect"))
}

async fn eventually<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..120 {
        if let Some(found) = check().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A pod of the `web` Deployment that is running.
async fn web_pod(session: &ClusterSession) -> ObjKey {
    use k8s_openapi::api::core::v1::Pod;
    use kube::api::{Api, ListParams};
    let pods: Api<Pod> = Api::namespaced(session.client().clone(), "default");
    eventually("a running web pod", async || {
        let list = pods.list(&ListParams::default().labels("app=web")).await.ok()?;
        let running = list.items.into_iter().find(|pod| {
            pod.metadata.deletion_timestamp.is_none()
                && pod.status.as_ref().is_some_and(|status| status.phase.as_deref() == Some("Running"))
        })?;
        Some(ObjKey::new(Some("default"), running.metadata.name.as_deref()?))
    })
    .await
}

#[tokio::test]
async fn live_logs_exec_and_port_forward() {
    let Some(session) = session().await else { return };
    let pod = web_pod(&session).await;

    // Logs: the line the container wrote when it started.
    let options = LogOptions { follow: false, ..LogOptions::default() };
    let lines: Vec<String> = session.logs(&pod, "main", &options).map(|line| line.unwrap().text).collect().await;
    assert!(lines.iter().any(|line| line == "listening"), "{lines:?}");

    // Exec with a terminal: type a command, read what it prints.
    let command: Vec<String> = plancia_core::exec::DEFAULT_SHELL.iter().map(|part| part.to_string()).collect();
    let mut shell = session.shell(&pod, "main", &command).await.expect("a shell");
    shell.resize(100, 30).await;
    shell.stdin.write_all(b"echo plancia-$((40+2)); exit\n").await.unwrap();
    let mut output = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), shell.stdout.read_to_end(&mut output)).await;
    let output = String::from_utf8_lossy(&output).into_owned();
    assert!(output.contains("plancia-42"), "{output}");
    shell.wait().await.expect("the shell ended well");

    // Port-forward: an HTTP request through a local port reaches the pod.
    let forward = session.forward(&pod, 8080, 0).await.expect("a forward");
    let mut connection = tokio::net::TcpStream::connect(("127.0.0.1", forward.local())).await.unwrap();
    connection.write_all(b"GET /index.html HTTP/1.0\r\n\r\n").await.unwrap();
    let mut answer = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), connection.read_to_string(&mut answer)).await;
    assert!(answer.contains("hello-from-plancia"), "{answer}");
    // Dropped, it no longer listens.
    let port = forward.local();
    drop(forward);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err());

    // The events about the pod are found by its name.
    let pods = ResourceKind::new("", "v1", "Pod", "pods", true);
    let events = session.events_for(&pods, &pod).await.expect("events");
    assert!(events.iter().any(|event| event.reason == "Started"), "{events:?}");
}

#[tokio::test]
async fn live_operations_and_yaml() {
    let Some(session) = session().await else { return };
    let deployments = ResourceKind::new("apps", "v1", "Deployment", "deployments", true);
    let web = ObjKey::new(Some("default"), "web");
    let replicas = async || session.fetch(&deployments, &web).await.unwrap().data["spec"]["replicas"].as_i64();

    session.operate(&Operation::Scale(3), &deployments, &web).await.expect("scale");
    assert_eq!(replicas().await, Some(3));
    session.operate(&Operation::Scale(2), &deployments, &web).await.expect("scale back");
    session.operate(&Operation::Pause(true), &deployments, &web).await.expect("pause");
    assert_eq!(session.fetch(&deployments, &web).await.unwrap().data["spec"]["paused"], true);
    session.operate(&Operation::Pause(false), &deployments, &web).await.expect("resume");
    session.operate(&Operation::Restart, &deployments, &web).await.expect("restart");
    let restarted = session.fetch(&deployments, &web).await.unwrap();
    assert!(restarted.data.pointer("/spec/template/metadata/annotations/kubectl.kubernetes.io~1restartedAt").is_some());

    // YAML: a dry run stores nothing, an apply does, a stale text is refused.
    let maps = ResourceKind::new("", "v1", "ConfigMap", "configmaps", true);
    let settings = ObjKey::new(Some("default"), "settings");
    let read = session.fetch(&maps, &settings).await.unwrap();
    let mode = read.data["data"]["mode"].as_str().unwrap().to_string();
    let other = if mode == "slow" { "fast" } else { "slow" };
    let yaml = plancia_core::yaml::to_yaml_whole(&read).replace(&format!("mode: {mode}"), &format!("mode: {other}"));
    let checked = session.apply_yaml(&maps, &settings, &yaml, true).await.expect("dry run");
    assert_eq!(checked.data["data"]["mode"], other);
    assert_eq!(session.fetch(&maps, &settings).await.unwrap().data["data"]["mode"], mode.as_str());
    session.apply_yaml(&maps, &settings, &yaml, false).await.expect("apply");
    assert_eq!(session.fetch(&maps, &settings).await.unwrap().data["data"]["mode"], other);
    let stale = session.apply_yaml(&maps, &settings, &yaml, false).await.unwrap_err();
    assert!(stale.to_string().contains("409"), "{stale}");

    // A CronJob runs now, and its Job is deleted again.
    let crons = ResourceKind::new("batch", "v1", "CronJob", "cronjobs", true);
    let said =
        session.operate(&Operation::Trigger, &crons, &ObjKey::new(Some("default"), "tick")).await.expect("trigger");
    let job = ObjKey::new(Some("default"), said.strip_prefix("Started job ").unwrap());
    let jobs = ResourceKind::new("batch", "v1", "Job", "jobs", true);
    assert!(session.fetch(&jobs, &job).await.is_ok());
    session.operate(&Operation::Delete, &jobs, &job).await.expect("delete");

    // The node is cordoned and released; a drain evicts the web pods,
    // which the Deployment starts again.
    let nodes = ResourceKind::new("", "v1", "Node", "nodes", false);
    let pod = web_pod(&session).await;
    let pods = ResourceKind::new("", "v1", "Pod", "pods", true);
    let node = session.fetch(&pods, &pod).await.unwrap().data["spec"]["nodeName"].as_str().unwrap().to_string();
    let node = ObjKey::new(None, &node);
    let said = session.operate(&Operation::Drain, &nodes, &node).await.expect("drain");
    assert!(said.starts_with("Drained: "), "{said}");
    assert_eq!(session.fetch(&nodes, &node).await.unwrap().data["spec"]["unschedulable"], true);
    session.operate(&Operation::Cordon(false), &nodes, &node).await.expect("uncordon");
    web_pod(&session).await;
}

/// One HTTP request through a local port; what came back.
async fn get(local: u16) -> String {
    let Ok(mut connection) = tokio::net::TcpStream::connect(("127.0.0.1", local)).await else { return String::new() };
    if connection.write_all(b"GET /index.html HTTP/1.0\r\n\r\n").await.is_err() {
        return String::new();
    }
    let mut answer = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), connection.read_to_string(&mut answer)).await;
    answer
}

/// A forward to the Service `web` (port 80, to the pods' port by name)
/// finds a ready pod, refuses a local port that is taken, and when its
/// pod is deleted says so, waits and carries to another pod on the same
/// local port.
#[tokio::test]
async fn live_a_forward_to_a_service_follows_its_pods() {
    use k8s_openapi::api::core::v1::Pod;
    use kube::api::{Api, DeleteParams};
    use plancia_core::forward::{Status, Target};
    let Some(session) = session().await else { return };
    web_pod(&session).await;
    let target = Target::service("default", "web");
    let forward = session.forward_to(&target, 80, 0).await.expect("a forward");
    let mut updates = Box::pin(forward.updates());
    let first = eventually("the forward to find a pod", async || match forward.status() {
        Status::Active { pod } => Some(pod),
        _ => None,
    })
    .await;
    assert!(get(forward.local()).await.contains("hello-from-plancia"), "the Service answers through {first}");

    // The local port is taken now: a second forward on it fails, with the
    // reason, and takes no other port.
    let taken = session.forward_to(&target, 80, forward.local()).await.unwrap_err().to_string();
    assert!(taken.contains(&format!("the local port {} is already in use", forward.local())), "{taken}");

    // Its pod goes away: the forward notices on the next connection, or
    // at its next look at the pod, and comes back through another pod.
    let pods: Api<Pod> = Api::namespaced(session.client().clone(), "default");
    pods.delete(&first, &DeleteParams::default().grace_period(0)).await.expect("delete the pod");
    let mut waited = false;
    let second = eventually("the forward to find another pod", async || {
        let _ = get(forward.local()).await;
        match forward.status() {
            Status::Retrying { .. } => {
                waited = true;
                None
            }
            Status::Active { pod } if pod != first => Some(pod),
            _ => None,
        }
    })
    .await;
    assert!(get(forward.local()).await.contains("hello-from-plancia"), "the Service answers through {second}");
    // The changes were reported in order: it waited, then it was active.
    let mut seen = Vec::new();
    while let Ok(Some(status)) = tokio::time::timeout(Duration::from_millis(200), updates.next()).await {
        seen.push(status);
    }
    assert!(waited || seen.iter().any(|status| matches!(status, Status::Retrying { .. })), "{seen:?}");
    assert_eq!(seen.last(), Some(&Status::Active { pod: second }), "{seen:?}");

    // A pod that is not there: the forward holds its port and keeps trying.
    let missing = session.forward_to(&Target::pod("default", "no-such-pod"), 8080, 0).await.expect("the port");
    let reason = eventually("the forward to say why it waits", async || match missing.status() {
        Status::Retrying { reason, .. } => Some(reason),
        _ => None,
    })
    .await;
    assert_eq!(reason, "the pod no-such-pod is not there");
    assert_eq!(get(missing.local()).await, "", "a connection is closed at once");
}
