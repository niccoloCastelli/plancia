//! Running a plan in the cluster: a command in a container, a temporary
//! pod, a debug container. (A local command needs no cluster call; see
//! [`local`](crate::local).)
//!
//! Whichever it is, the caller gets one thing: what the command writes,
//! somewhere to write what is typed when it is interactive, and at the
//! end its exit code. A temporary pod is removed when the run is
//! finished or cancelled.

use std::pin::Pin;
use std::time::Duration;

use futures::AsyncReadExt as _;
use k8s_openapi::api::core::v1::{ContainerState, ContainerStatus, Pod};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status;
use kube::Client;
use kube::api::{
    Api, AttachParams, AttachedProcess, DeleteParams, LogParams, Patch, PatchParams, PostParams, TerminalSize,
};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite};
use tokio::sync::mpsc;

use crate::library::slug;
use crate::{Mode, Plan};

/// The container of a temporary pod.
const MAIN: &str = "main";

/// How long a pod or a debug container may take to start.
const START_TIMEOUT: Duration = Duration::from_secs(180);

/// Reasons a container waits for that do not go away by waiting.
const HOPELESS: [&str; 5] =
    ["ErrImagePull", "ImagePullBackOff", "InvalidImageName", "CreateContainerConfigError", "CreateContainerError"];

/// What the kubelet says while it cannot read a Secret or a ConfigMap of
/// a pod yet. It happens to a pod that names one another pod named a
/// moment ago (a run started again, the runs of a batch): the kubelet is
/// refused until the API server knows the new pod may read it, and asks
/// again after a pause that grows to half a minute. It passes by itself.
const NOT_YET: &str = "failed to sync";

/// How long the kubelet is given to read them.
const PATIENCE: Duration = Duration::from_secs(75);

/// Whether a container that waits for `reason` will not start: at once
/// for what waiting does not mend, after [`PATIENCE`] for what it does.
fn gives_up(reason: &str, message: &str, lasted: Duration) -> bool {
    HOPELESS.contains(&reason) && (!message.contains(NOT_YET) || lasted >= PATIENCE)
}

/// A command running in the cluster.
pub struct Remote {
    /// What is typed goes here, when the plan is interactive.
    pub stdin: Option<Pin<Box<dyn AsyncWrite + Send>>>,
    /// What the command writes. Closed when it has ended.
    pub output: mpsc::Receiver<Vec<u8>>,
    resize: Option<futures::channel::mpsc::Sender<TerminalSize>>,
    process: Option<AttachedProcess>,
    place: Place,
}

/// Where the command runs, and so how its exit code is found.
enum Place {
    Exec,
    Pod { api: Api<Pod>, name: String },
    Debug { api: Api<Pod>, pod: String, container: String },
}

/// Send what `reader` gives to `output` until it ends.
fn pump(mut reader: impl AsyncRead + Unpin + Send + 'static, output: mpsc::Sender<Vec<u8>>) {
    tokio::spawn(async move {
        let mut buffer = [0u8; 8192];
        while let Ok(count @ 1..) = reader.read(&mut buffer).await {
            if output.send(buffer[..count].to_vec()).await.is_err() {
                break;
            }
        }
    });
}

/// Said when a terminal is attached to a container that already runs:
/// what it wrote before is not repeated.
const ATTACHED: &str = "Attached. If nothing shows, press Enter.";

fn attach_params(interactive: bool, container: &str) -> AttachParams {
    let params = if interactive { AttachParams::interactive_tty() } else { AttachParams::default() };
    params.container(container)
}

/// Take the streams of an attached process.
fn streams(
    mut process: AttachedProcess,
    interactive: bool,
    place: Place,
    sender: mpsc::Sender<Vec<u8>>,
    output: mpsc::Receiver<Vec<u8>>,
) -> Remote {
    if let Some(stdout) = process.stdout() {
        pump(stdout, sender.clone());
    }
    if let Some(stderr) = process.stderr() {
        pump(stderr, sender);
    }
    let stdin = process.stdin().filter(|_| interactive).map(|stdin| Box::pin(stdin) as Pin<Box<dyn AsyncWrite + Send>>);
    Remote { stdin, output, resize: process.terminal_size(), process: Some(process), place }
}

/// Follow the logs of a container that takes no input.
async fn follow(api: &Api<Pod>, pod: &str, container: &str, sender: mpsc::Sender<Vec<u8>>) -> Result<(), String> {
    let params = LogParams { follow: true, container: Some(container.to_string()), ..LogParams::default() };
    let logs = api.log_stream(pod, &params).await.map_err(|err| err.to_string())?;
    tokio::spawn(async move {
        let mut logs = Box::pin(logs);
        let mut buffer = [0u8; 8192];
        while let Ok(count @ 1..) = logs.read(&mut buffer).await {
            // A terminal wants a carriage return before each new line.
            let text = String::from_utf8_lossy(&buffer[..count]).replace('\n', "\r\n");
            if sender.send(text.into_bytes()).await.is_err() {
                break;
            }
        }
    });
    Ok(())
}

fn status_of<'a>(pod: &'a Pod, container: &str, ephemeral: bool) -> Option<&'a ContainerStatus> {
    let status = pod.status.as_ref()?;
    let list = if ephemeral { &status.ephemeral_container_statuses } else { &status.container_statuses };
    list.as_ref()?.iter().find(|status| status.name == container)
}

/// Wait until a container runs or has ended. `Err` when it cannot start.
async fn started(api: &Api<Pod>, pod: &str, container: &str, ephemeral: bool) -> Result<(), String> {
    let wait = async {
        // Since when the kubelet says it cannot read the pod's Secrets yet.
        let mut stuck: Option<tokio::time::Instant> = None;
        loop {
            let found = api.get(pod).await.map_err(|err| err.to_string())?;
            let phase = found.status.as_ref().and_then(|status| status.phase.clone()).unwrap_or_default();
            match status_of(&found, container, ephemeral).and_then(|status| status.state.as_ref()) {
                Some(ContainerState { running: Some(_), .. } | ContainerState { terminated: Some(_), .. }) => {
                    return Ok(());
                }
                Some(ContainerState { waiting: Some(waiting), .. }) => {
                    let reason = waiting.reason.clone().unwrap_or_default();
                    let message = waiting.message.clone().unwrap_or_default();
                    if !message.contains(NOT_YET) {
                        stuck = None;
                    }
                    let since = *stuck.get_or_insert_with(tokio::time::Instant::now);
                    if gives_up(&reason, &message, since.elapsed()) {
                        return Err(format!("the container cannot start: {reason} {message}").trim().to_string());
                    }
                }
                _ if !ephemeral && phase == "Failed" => {
                    let message = found.status.and_then(|status| status.message).unwrap_or_default();
                    return Err(format!("the pod failed {message}").trim().to_string());
                }
                _ => {}
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    match tokio::time::timeout(START_TIMEOUT, wait).await {
        Ok(result) => result,
        Err(_) => Err(format!("the container did not start in {} seconds", START_TIMEOUT.as_secs())),
    }
}

/// The exit code of a container that has ended, waiting a little for the
/// cluster to say so.
async fn exit_code(api: &Api<Pod>, pod: &str, container: &str, ephemeral: bool) -> Result<i32, String> {
    for _ in 0..60 {
        let found = api.get(pod).await.map_err(|err| err.to_string())?;
        let ended = status_of(&found, container, ephemeral)
            .and_then(|status| status.state.as_ref())
            .and_then(|state| state.terminated.as_ref());
        if let Some(ended) = ended {
            return Ok(ended.exit_code);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err("the cluster did not say how the command ended".to_string())
}

/// The exit code in what the API server says at the end of an exec.
fn exec_code(status: Option<Status>) -> Result<i32, String> {
    let Some(status) = status else { return Ok(0) };
    if status.status.as_deref() != Some("Failure") {
        return Ok(0);
    }
    let code = status
        .details
        .as_ref()
        .and_then(|details| details.causes.as_ref())
        .and_then(|causes| causes.iter().find(|cause| cause.reason.as_deref() == Some("ExitCode")))
        .and_then(|cause| cause.message.as_ref()?.parse().ok());
    code.ok_or_else(|| status.message.unwrap_or_else(|| "the command failed".to_string()))
}

/// The manifest of the temporary pod of a plan.
pub fn pod_manifest(plan: &Plan) -> serde_json::Value {
    let mut manifest = json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "generateName": format!("plancia-{}-", slug(&plan.automation)),
            "labels": {"app.kubernetes.io/managed-by": "plancia", "plancia.dev/automation": slug(&plan.automation)},
        },
        "spec": {
            "restartPolicy": "Never",
            "containers": [{
                "name": MAIN,
                "image": plan.image,
                "command": plan.command,
                "stdin": plan.interactive,
                "tty": plan.interactive,
            }],
        },
    });
    // What the automation adds to the pod. Nothing is written for what
    // it leaves out, so the cluster's defaults hold.
    if let Some(options) = &plan.pod_options {
        let spec = &mut manifest["spec"];
        if let Some(account) = &options.service_account {
            spec["serviceAccountName"] = json!(account);
        }
        if let Some(node) = &options.node_name {
            spec["nodeName"] = json!(node);
        }
        if !options.node_selector.is_empty() {
            spec["nodeSelector"] = json!(options.node_selector);
        }
        // A volume is two things in a Pod: what it is, and where the
        // container finds it.
        let (mut volumes, mut mounts) = (Vec::new(), Vec::new());
        for (at, volume) in options.volumes.iter().enumerate() {
            let name = volume.name_at(at);
            let mut source = json!({"name": name});
            if let Some(claim) = &volume.persistent_volume_claim {
                source["persistentVolumeClaim"] = json!({"claimName": claim, "readOnly": volume.read_only});
            } else if let Some(map) = &volume.config_map {
                source["configMap"] = json!({"name": map});
            } else if let Some(secret) = &volume.secret {
                source["secret"] = json!({"secretName": secret});
            } else if let Some(path) = &volume.host_path {
                source["hostPath"] = json!({"path": path});
            } else {
                source["emptyDir"] = json!({});
            }
            volumes.push(source);
            let mut mount = json!({"name": name, "mountPath": volume.mount_path});
            if volume.read_only {
                mount["readOnly"] = json!(true);
            }
            if let Some(sub_path) = &volume.sub_path {
                mount["subPath"] = json!(sub_path);
            }
            mounts.push(mount);
        }
        if !volumes.is_empty() {
            spec["volumes"] = json!(volumes);
        }
        let container = &mut spec["containers"][0];
        environment(container, options);
        if let Some(resources) = &options.resources {
            container["resources"] = json!(resources);
        }
        if !mounts.is_empty() {
            container["volumeMounts"] = json!(mounts);
        }
    }
    manifest
}

/// Give a container the variables of the automation, written as
/// Kubernetes reads them.
fn environment(container: &mut serde_json::Value, options: &crate::PodOptions) {
    if !options.env.is_empty() {
        container["env"] = json!(options.env);
    }
    if !options.env_from.is_empty() {
        container["envFrom"] = json!(options.env_from);
    }
}

/// The patch that adds the debug container of a plan to its pod.
pub fn debug_patch(plan: &Plan, name: &str) -> serde_json::Value {
    let mut container = json!({
        "name": name,
        "image": plan.image,
        "command": plan.command,
        "stdin": plan.interactive,
        "tty": plan.interactive,
        "targetContainerName": plan.container,
    });
    if let Some(options) = &plan.pod_options {
        environment(&mut container, options);
    }
    json!({"spec": {"ephemeralContainers": [container]}})
}

/// Start what a plan says in the cluster. `say` is told what happens
/// while the caller waits. Not for local plans.
pub async fn open(client: &Client, plan: &Plan, say: &(dyn Fn(String) + Sync)) -> Result<Remote, String> {
    let namespace = plan.namespace.as_deref().unwrap_or("default");
    let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let (sender, output) = mpsc::channel(64);
    let failed = |err: kube::Error| match err {
        kube::Error::Api(status) => status.message.clone(),
        other => other.to_string(),
    };
    match plan.mode {
        Mode::Local => Err("a local command does not run in the cluster".to_string()),
        Mode::Exec => {
            let (pod, container) =
                (plan.pod.as_deref().unwrap_or_default(), plan.container.as_deref().unwrap_or_default());
            let params = attach_params(plan.interactive, container);
            let process = api.exec(pod, plan.command.clone(), &params).await.map_err(failed)?;
            Ok(streams(process, plan.interactive, Place::Exec, sender, output))
        }
        Mode::Pod => {
            let manifest: Pod = serde_json::from_value(pod_manifest(plan)).map_err(|err| err.to_string())?;
            let created = api.create(&PostParams::default(), &manifest).await.map_err(failed)?;
            let name = created.metadata.name.unwrap_or_default();
            say(format!("Started pod {namespace}/{name}. Waiting for it to run..."));
            let place = Place::Pod { api: api.clone(), name: name.clone() };
            let attached = async {
                started(&api, &name, MAIN, false).await?;
                if plan.interactive {
                    let process = api.attach(&name, &attach_params(true, MAIN)).await.map_err(failed)?;
                    say(ATTACHED.to_string());
                    return Ok(Some(process));
                }
                follow(&api, &name, MAIN, sender.clone()).await?;
                Ok(None)
            };
            match attached.await {
                Ok(Some(process)) => Ok(streams(process, true, place, sender, output)),
                Ok(None) => Ok(Remote { stdin: None, output, resize: None, process: None, place }),
                Err(error) => {
                    // Nothing runs in it: it goes at once.
                    remove(&api, &name).await;
                    Err(error)
                }
            }
        }
        Mode::Debug => {
            let pod = plan.pod.clone().unwrap_or_default();
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let container = format!("plancia-debug-{:05x}", nanos & 0xf_ffff);
            let patch = debug_patch(plan, &container);
            api.patch_ephemeral_containers(&pod, &PatchParams::default(), &Patch::Strategic(patch))
                .await
                .map_err(failed)?;
            say(format!("Added container {container} to pod {namespace}/{pod}. Waiting for it to run..."));
            started(&api, &pod, &container, true).await?;
            let place = Place::Debug { api: api.clone(), pod: pod.clone(), container: container.clone() };
            if plan.interactive {
                let process = api.attach(&pod, &attach_params(true, &container)).await.map_err(failed)?;
                say(ATTACHED.to_string());
                Ok(streams(process, true, place, sender, output))
            } else {
                follow(&api, &pod, &container, sender).await?;
                Ok(Remote { stdin: None, output, resize: None, process: None, place })
            }
        }
    }
}

async fn remove(api: &Api<Pod>, name: &str) {
    let _ = api.delete(name, &DeleteParams::default().grace_period(0)).await;
}

impl Remote {
    /// Tell the command how large the terminal is, in characters.
    pub async fn resize(&mut self, columns: u16, rows: u16) {
        use futures::SinkExt;
        if let Some(resize) = &mut self.resize {
            let _ = resize.send(TerminalSize { width: columns, height: rows }).await;
        }
    }

    /// What is left behind in the cluster, in words, for the end of the run.
    pub fn leaves(&self) -> Option<String> {
        match &self.place {
            Place::Debug { container, pod, .. } => {
                Some(format!("Container {container} stays listed in pod {pod}: Kubernetes keeps debug containers."))
            }
            _ => None,
        }
    }

    /// The command has ended (its output is closed): its exit code. The
    /// temporary pod is removed.
    pub async fn finish(mut self) -> Result<i32, String> {
        let said = match self.process.take() {
            Some(mut process) => {
                let status = process.take_status();
                drop(self.stdin.take());
                let _ = process.join().await;
                match status {
                    Some(status) => status.await,
                    None => None,
                }
            }
            None => None,
        };
        match &self.place {
            Place::Exec => exec_code(said),
            Place::Pod { api, name } => {
                let code = exit_code(api, name, MAIN, false).await;
                remove(api, name).await;
                code
            }
            Place::Debug { api, pod, container } => exit_code(api, pod, container, true).await,
        }
    }

    /// Give the run up: the connection is closed and the temporary pod
    /// removed. A command started with exec may go on in its container,
    /// as with `kubectl exec`.
    pub async fn cancel(mut self) {
        if let Some(process) = self.process.take() {
            process.abort();
        }
        if let Place::Pod { api, name } = &self.place {
            remove(api, name).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{Automation, Target};

    #[test]
    fn the_pod_and_the_debug_container_say_what_the_plan_says() {
        let pod = Automation::parse(
            "name: DNS check\nmode: pod\nimage: busybox:1.36\ncommand: [nslookup, kubernetes.default]\n",
        )
        .unwrap();
        let manifest = pod_manifest(&pod.plan(None, "lab", &BTreeMap::new()).unwrap());
        assert_eq!(manifest["metadata"]["generateName"], "plancia-dns-check-");
        assert_eq!(manifest["metadata"]["labels"]["app.kubernetes.io/managed-by"], "plancia");
        assert_eq!(manifest["spec"]["restartPolicy"], "Never", "it runs once");
        let container = &manifest["spec"]["containers"][0];
        assert_eq!(container["image"], "busybox:1.36");
        assert_eq!(container["command"], json!(["nslookup", "kubernetes.default"]));
        assert_eq!((container["stdin"].clone(), container["tty"].clone()), (json!(false), json!(false)));
        let spec = manifest["spec"].as_object().unwrap();
        assert_eq!(spec.keys().collect::<Vec<_>>(), ["restartPolicy", "containers"], "nothing else unless asked for");
        assert_eq!(container.as_object().unwrap().len(), 5, "no env unless asked for");
        let typed: Result<Pod, _> = serde_json::from_value(manifest);
        assert!(typed.is_ok());

        let debug = Automation::parse(
            "name: Tools\nappliesTo: [Pod]\nmode: debug\nimage: busybox\ncommand: [sh]\ninteractive: true\n",
        )
        .unwrap();
        let target =
            Target { kind: "Pod".into(), name: "web-1".into(), containers: vec!["web".into()], ..Target::default() };
        let patch = debug_patch(&debug.plan(Some(&target), "lab", &BTreeMap::new()).unwrap(), "plancia-debug-1");
        let added = &patch["spec"]["ephemeralContainers"][0];
        assert_eq!(added["targetContainerName"], "web", "it sees the processes of the pod's container");
        assert_eq!((added["stdin"].clone(), added["tty"].clone()), (json!(true), json!(true)));
    }

    #[test]
    fn the_pod_gets_the_service_account_the_environment_and_the_node_of_the_automation() {
        let automation = Automation::parse(
            r#"
name: Migration
mode: pod
image: busybox:1.36
command: [env]
pod:
  serviceAccount: migrator
  nodeName: worker-2
  nodeSelector: { kubernetes.io/arch: amd64 }
  env:
    - { name: PGHOST, value: "db.{{ cluster.context }}" }
    - name: PGPASSWORD
      valueFrom: { secretKeyRef: { name: db-credentials, key: password } }
    - name: LEVEL
      valueFrom: { configMapKeyRef: { name: app, key: level } }
  envFrom:
    - secretRef: { name: migrate-secrets }
    - configMapRef: { name: migrate-config }
      prefix: APP_
"#,
        )
        .unwrap();
        let manifest = pod_manifest(&automation.plan(None, "lab", &BTreeMap::new()).unwrap());
        let spec = &manifest["spec"];
        assert_eq!(spec["serviceAccountName"], "migrator");
        assert_eq!(spec["nodeName"], "worker-2");
        assert_eq!(spec["nodeSelector"], json!({"kubernetes.io/arch": "amd64"}));
        let container = &spec["containers"][0];
        assert_eq!(
            container["env"],
            json!([
                {"name": "PGHOST", "value": "db.lab"},
                {"name": "PGPASSWORD", "valueFrom": {"secretKeyRef": {"name": "db-credentials", "key": "password"}}},
                {"name": "LEVEL", "valueFrom": {"configMapKeyRef": {"name": "app", "key": "level"}}},
            ])
        );
        assert_eq!(
            container["envFrom"],
            json!([
                {"secretRef": {"name": "migrate-secrets"}},
                {"configMapRef": {"name": "migrate-config"}, "prefix": "APP_"},
            ])
        );
        // It is a Pod as Kubernetes types it, with every reference where it belongs.
        let typed: Pod = serde_json::from_value(manifest).unwrap();
        let spec = typed.spec.unwrap();
        assert_eq!(spec.service_account_name.as_deref(), Some("migrator"));
        let main = &spec.containers[0];
        let env = main.env.as_ref().unwrap();
        assert_eq!(env[1].value_from.as_ref().unwrap().secret_key_ref.as_ref().unwrap().key, "password");
        assert_eq!(env[2].value_from.as_ref().unwrap().config_map_key_ref.as_ref().unwrap().name, "app");
        let from = main.env_from.as_ref().unwrap();
        assert_eq!(from[0].secret_ref.as_ref().unwrap().name, "migrate-secrets");
        assert_eq!(from[1].prefix.as_deref(), Some("APP_"));
    }

    #[test]
    fn the_pod_gets_its_resources_and_volumes_and_a_debug_container_its_environment() {
        let automation = Automation::parse(
            r#"
name: Backup
mode: pod
image: busybox:1.36
command: [ls, /data]
pod:
  resources:
    requests: { cpu: 250m, memory: 256Mi }
    limits: { memory: 1Gi }
  volumes:
    - { mountPath: /data, readOnly: true, persistentVolumeClaim: data-db-0 }
    - { name: settings, mountPath: /etc/app, configMap: app }
    - { mountPath: /etc/keys, secret: keys, subPath: repo }
    - { mountPath: /scratch, emptyDir: true }
    - { mountPath: /host/log, hostPath: /var/log }
"#,
        )
        .unwrap();
        let manifest = pod_manifest(&automation.plan(None, "lab", &BTreeMap::new()).unwrap());
        let spec = &manifest["spec"];
        assert_eq!(
            spec["volumes"],
            json!([
                {"name": "volume-1", "persistentVolumeClaim": {"claimName": "data-db-0", "readOnly": true}},
                {"name": "settings", "configMap": {"name": "app"}},
                {"name": "volume-3", "secret": {"secretName": "keys"}},
                {"name": "volume-4", "emptyDir": {}},
                {"name": "volume-5", "hostPath": {"path": "/var/log"}},
            ])
        );
        let container = &spec["containers"][0];
        assert_eq!(
            container["volumeMounts"],
            json!([
                {"name": "volume-1", "mountPath": "/data", "readOnly": true},
                {"name": "settings", "mountPath": "/etc/app"},
                {"name": "volume-3", "mountPath": "/etc/keys", "subPath": "repo"},
                {"name": "volume-4", "mountPath": "/scratch"},
                {"name": "volume-5", "mountPath": "/host/log"},
            ])
        );
        assert_eq!(
            container["resources"],
            json!({"requests": {"cpu": "250m", "memory": "256Mi"}, "limits": {"memory": "1Gi"}})
        );
        let typed: Pod = serde_json::from_value(manifest).unwrap();
        let spec = typed.spec.unwrap();
        assert_eq!(spec.volumes.as_ref().unwrap()[2].secret.as_ref().unwrap().secret_name.as_deref(), Some("keys"));
        let limits = spec.containers[0].resources.as_ref().unwrap().limits.as_ref().unwrap();
        assert_eq!(limits["memory"].0, "1Gi");

        // A debug container gets the variables, and nothing else is added.
        let debug = Automation::parse(
            r#"
name: Tools
appliesTo: [Pod]
mode: debug
image: busybox
command: [env]
pod:
  env:
    - { name: TARGET, value: "{{ resource.name }}" }
    - name: PASSWORD
      valueFrom: { secretKeyRef: { name: db, key: password } }
  envFrom:
    - configMapRef: { name: tools }
"#,
        )
        .unwrap();
        let target =
            Target { kind: "Pod".into(), name: "web-1".into(), containers: vec!["web".into()], ..Target::default() };
        let patch = debug_patch(&debug.plan(Some(&target), "lab", &BTreeMap::new()).unwrap(), "plancia-debug-1");
        let added = &patch["spec"]["ephemeralContainers"][0];
        assert_eq!(added["env"][0], json!({"name": "TARGET", "value": "web-1"}));
        assert_eq!(added["env"][1]["valueFrom"]["secretKeyRef"]["key"], "password");
        assert_eq!(added["envFrom"], json!([{"configMapRef": {"name": "tools"}}]));
        assert_eq!(added.as_object().unwrap().len(), 8);
    }

    #[test]
    fn a_kubelet_that_cannot_read_the_secret_yet_is_given_time() {
        // What waiting does not mend is given up at once.
        assert!(gives_up("ErrImagePull", "", Duration::ZERO));
        assert!(gives_up("CreateContainerConfigError", "secret \"db\" not found", Duration::ZERO));
        assert!(gives_up("CreateContainerConfigError", "couldn't find key password in Secret shop/db", Duration::ZERO));
        // The kubelet still reads the pod's Secret or ConfigMap: not yet.
        let not_yet = "failed to sync secret cache: timed out waiting for the condition";
        assert!(!gives_up("CreateContainerConfigError", not_yet, Duration::from_secs(40)));
        assert!(gives_up("CreateContainerConfigError", not_yet, PATIENCE));
        let map = "failed to sync configmap cache: timed out waiting for the condition";
        assert!(!gives_up("CreateContainerConfigError", map, Duration::ZERO));
        // Being made is not a reason to give up, however long.
        assert!(!gives_up("ContainerCreating", "", Duration::from_secs(120)));
    }

    #[test]
    fn the_exit_code_of_an_exec_is_read_from_what_the_server_says() {
        assert_eq!(exec_code(None), Ok(0));
        let said = |value: serde_json::Value| serde_json::from_value::<Status>(value).unwrap();
        assert_eq!(exec_code(Some(said(json!({"status": "Success"})))), Ok(0));
        let failure = json!({
            "status": "Failure", "message": "command terminated with non-zero exit code",
            "details": {"causes": [{"reason": "ExitCode", "message": "3"}]},
        });
        assert_eq!(exec_code(Some(said(failure))), Ok(3));
        let refused = json!({"status": "Failure", "message": "container not found"});
        assert_eq!(exec_code(Some(said(refused))), Err("container not found".to_string()));
    }
}
