//! A shell on a node, the usual way: a short-lived privileged pod pinned
//! to the node, sharing the host's process, network and IPC namespaces,
//! in which `nsenter` enters the namespaces of the node's first process.
//! The shell that opens is root on the node.
//!
//! The pod is Plancia's for as long as the shell lasts: it is deleted
//! when the shell ends, when its terminal is closed and when it could
//! not be started. For what none of these catches (a killed process, a
//! lost connection) the pod has a deadline after which the kubelet
//! stops it ([`DEADLINE_SECONDS`]), and pods that ended are removed the
//! next time a node shell is opened ([`ClusterSession::sweep_node_shells`]).

use std::time::Duration;

use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, DeleteParams, ListParams, PostParams};

use crate::exec::Shell;
use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// The image a node shell's pod runs unless the settings name another:
/// small, and with `nsenter` and `sleep` in it.
pub const DEFAULT_IMAGE: &str = "docker.io/library/alpine:3";
/// The namespace the pod is made in unless the settings name another:
/// the one that admits privileged pods on every cluster.
pub const DEFAULT_NAMESPACE: &str = "kube-system";
/// After this long the kubelet stops the pod, whatever became of the
/// shell: twelve hours.
pub const DEADLINE_SECONDS: i64 = 12 * 3600;
/// The label of the pods of node shells; its value is `"true"`.
pub const LABEL: &str = "plancia.dev/node-shell";
/// The name of the pod's one container.
pub const CONTAINER: &str = "shell";
/// How long the pod may take to run: the image may have to be pulled.
const START_TIMEOUT: Duration = Duration::from_secs(120);

/// The image and the namespace of a node shell's pod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub image: String,
    pub namespace: String,
}

impl Default for Options {
    fn default() -> Self {
        Self { image: DEFAULT_IMAGE.to_string(), namespace: DEFAULT_NAMESPACE.to_string() }
    }
}

impl Options {
    /// The options of the settings: what is empty there is the default.
    pub fn from_settings(image: &str, namespace: &str) -> Self {
        let or = |value: &str, default: &str| {
            let value = value.trim();
            if value.is_empty() { default.to_string() } else { value.to_string() }
        };
        Self { image: or(image, DEFAULT_IMAGE), namespace: or(namespace, DEFAULT_NAMESPACE) }
    }
}

/// The command that runs in the pod and becomes the shell on the node:
/// into the mount, host name, IPC, network and process namespaces of
/// the node's first process, then bash where the node has it, else sh.
pub const ENTER: [&str; 11] = ["nsenter", "-t", "1", "-m", "-u", "-i", "-n", "-p", "--", "sh", "-c"];
const LOGIN: &str = "command -v bash >/dev/null 2>&1 && exec bash -l || exec sh -l";

/// The whole command of the shell.
pub fn command() -> Vec<String> {
    ENTER.iter().map(|part| part.to_string()).chain([LOGIN.to_string()]).collect()
}

/// A name for the pod of a shell on `node`: `plancia-node-shell-`, the
/// node's name as far as a pod's name has room, and `tag` to tell it
/// from another shell on the same node.
pub fn pod_name(node: &str, tag: &str) -> String {
    let node: String = node
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(63 - "plancia-node-shell--".len() - tag.len())
        .collect();
    format!("plancia-node-shell-{}-{tag}", node.trim_end_matches('-'))
}

/// A tag that differs from one shell to the next: five letters and
/// digits out of the clock and the process.
pub fn fresh_tag() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut seed = (nanos as u64) ^ ((std::process::id() as u64) << 32) ^ ((nanos >> 64) as u64);
    // SplitMix64: neighbouring clocks give unlike tags.
    seed = (seed ^ (seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    seed = (seed ^ (seed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    seed ^= seed >> 31;
    (0..5)
        .map(|at| {
            let digit = ((seed >> (at * 6)) % 36) as u8;
            (if digit < 10 { b'0' + digit } else { b'a' + digit - 10 }) as char
        })
        .collect()
}

/// The name and the namespace of the pod of a new shell on `node`.
pub fn pod_key(node: &str, options: &Options) -> ObjKey {
    ObjKey::new(Some(&options.namespace), &pod_name(node, &fresh_tag()))
}

/// The pod of a shell on `node`.
pub fn manifest(node: &str, name: &str, options: &Options) -> serde_json::Value {
    serde_json::json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": name,
            "namespace": options.namespace,
            "labels": {"app.kubernetes.io/managed-by": "plancia", LABEL: "true"},
            "annotations": {"plancia.dev/node": node},
        },
        "spec": {
            // Straight to the node, past the scheduler: a cordoned node
            // takes it too.
            "nodeName": node,
            "hostPID": true,
            "hostNetwork": true,
            "hostIPC": true,
            "restartPolicy": "Never",
            "terminationGracePeriodSeconds": 0,
            "activeDeadlineSeconds": DEADLINE_SECONDS,
            "enableServiceLinks": false,
            "automountServiceAccountToken": false,
            // Every taint is tolerated: a node that evicts the rest keeps it.
            "tolerations": [{"operator": "Exists"}],
            "containers": [{
                "name": CONTAINER,
                "image": options.image,
                "imagePullPolicy": "IfNotPresent",
                // It only waits; the shell is a command run in it.
                "command": ["sleep", DEADLINE_SECONDS.to_string()],
                "securityContext": {"privileged": true},
                "resources": {"requests": {"cpu": "10m", "memory": "16Mi"}},
            }],
        },
    })
}

/// Why a pod is not running yet, when it is the kind of reason that
/// does not pass by itself: the image cannot be pulled, the container
/// cannot be made.
fn stuck(pod: &Pod) -> Option<String> {
    let status = pod.status.as_ref()?;
    let waiting = status
        .container_statuses
        .iter()
        .flatten()
        .filter_map(|container| container.state.as_ref()?.waiting.as_ref())
        .find(|waiting| {
            matches!(
                waiting.reason.as_deref(),
                Some(
                    "ErrImagePull"
                        | "ImagePullBackOff"
                        | "InvalidImageName"
                        | "CreateContainerError"
                        | "CreateContainerConfigError"
                        | "ErrImageNeverPull"
                )
            )
        })?;
    let reason = waiting.reason.clone().unwrap_or_default();
    Some(match &waiting.message {
        Some(message) if !message.is_empty() => format!("{reason}: {message}"),
        _ => reason,
    })
}

impl ClusterSession {
    /// Make the pod `pod` (named by [`pod_key`]) of a shell on `node` and
    /// wait until it runs. The pod is deleted again when it does not
    /// come to run. Whoever calls this knows the pod's name beforehand,
    /// and so can delete it also when the call itself is given up.
    pub async fn start_node_shell(&self, node: &str, pod: &ObjKey, options: &Options) -> Result<(), SessionError> {
        let action = format!("open a shell on node {node}");
        // A root shell on a node can change anything.
        self.gate.allow(&action)?;
        let api: Api<Pod> = Api::namespaced(self.client.clone(), &options.namespace);
        let made: Pod = serde_json::from_value(manifest(node, &pod.name, options))
            .map_err(|err| SessionError::Other { action: action.clone(), message: err.to_string() })?;
        bounded(&self.server, self.options.request_timeout, api.create(&PostParams::default(), &made))
            .await?
            .map_err(|err| classify(err, &self.server, &action))?;
        match self.await_running(&api, &pod.name, &action).await {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.remove_node_shell(pod).await;
                Err(error)
            }
        }
    }

    async fn await_running(&self, api: &Api<Pod>, name: &str, action: &str) -> Result<(), SessionError> {
        let other = |message: String| SessionError::Other { action: action.to_string(), message };
        let started = tokio::time::Instant::now();
        loop {
            let pod = bounded(&self.server, self.options.request_timeout, api.get(name))
                .await?
                .map_err(|err| classify(err, &self.server, action))?;
            let phase = pod.status.as_ref().and_then(|status| status.phase.clone()).unwrap_or_default();
            match phase.as_str() {
                "Running" => return Ok(()),
                "Failed" | "Succeeded" => {
                    let why = pod.status.as_ref().and_then(|status| status.message.clone()).unwrap_or_default();
                    return Err(other(format!("its pod {name} ended before the shell could start{}", after(&why))));
                }
                _ => {}
            }
            if let Some(why) = stuck(&pod) {
                return Err(other(format!("its pod {name} cannot start ({why})")));
            }
            if started.elapsed() > START_TIMEOUT {
                return Err(other(format!("its pod {name} was not running after {} s", START_TIMEOUT.as_secs())));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// The shell on the node, through the pod [`start_node_shell`] made.
    ///
    /// [`start_node_shell`]: ClusterSession::start_node_shell
    pub async fn node_shell(&self, pod: &ObjKey) -> Result<Shell, SessionError> {
        self.shell(pod, CONTAINER, &command()).await
    }

    /// Delete the pod of a node shell, at once. A pod that is already
    /// gone is no failure.
    pub async fn remove_node_shell(&self, pod: &ObjKey) -> Result<(), SessionError> {
        let action = format!("delete the pod of the node shell {pod}");
        let api: Api<Pod> = match &pod.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::default_namespaced(self.client.clone()),
        };
        let params = DeleteParams::default().grace_period(0);
        match bounded(&self.server, self.options.request_timeout, api.delete(&pod.name, &params)).await? {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
            Err(err) => Err(classify(err, &self.server, &action)),
        }
    }

    /// Delete the pods of node shells in `namespace` that have ended:
    /// what a shell left behind when it could not clean up after
    /// itself. Pods that still run are another shell's and stay.
    /// Returns how many were deleted.
    pub async fn sweep_node_shells(&self, namespace: &str) -> Result<usize, SessionError> {
        let action = "clear the pods of ended node shells";
        self.gate.allow(action)?;
        let api: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let params = ListParams::default().labels(&format!("{LABEL}=true"));
        let pods = bounded(&self.server, self.options.request_timeout, api.list(&params))
            .await?
            .map_err(|err| classify(err, &self.server, action))?;
        let mut deleted = 0;
        for pod in pods {
            let phase = pod.status.as_ref().and_then(|status| status.phase.as_deref());
            let (Some("Succeeded" | "Failed"), Some(name)) = (phase, pod.metadata.name.as_deref()) else { continue };
            if self.remove_node_shell(&ObjKey::new(Some(namespace), name)).await.is_ok() {
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}

fn after(why: &str) -> String {
    if why.is_empty() { String::new() } else { format!(": {why}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pod_is_privileged_pinned_and_short_lived() {
        let options = Options::default();
        let pod = manifest("worker-1", "plancia-node-shell-worker-1-ab12c", &options);
        assert_eq!(pod["metadata"]["namespace"], "kube-system");
        assert_eq!(pod["metadata"]["labels"][LABEL], "true");
        assert_eq!(pod["metadata"]["labels"]["app.kubernetes.io/managed-by"], "plancia");
        let spec = &pod["spec"];
        assert_eq!(spec["nodeName"], "worker-1");
        assert_eq!(
            (&spec["hostPID"], &spec["hostNetwork"], &spec["hostIPC"]),
            (&true.into(), &true.into(), &true.into())
        );
        assert_eq!(spec["restartPolicy"], "Never");
        assert_eq!(spec["terminationGracePeriodSeconds"], 0);
        assert_eq!(spec["activeDeadlineSeconds"], 43_200);
        assert_eq!(spec["automountServiceAccountToken"], false);
        // Every taint, whatever its key or effect.
        assert_eq!(spec["tolerations"], serde_json::json!([{"operator": "Exists"}]));
        let container = &spec["containers"][0];
        assert_eq!(container["name"], CONTAINER);
        assert_eq!(container["image"], DEFAULT_IMAGE);
        assert_eq!(container["securityContext"]["privileged"], true);
        assert_eq!(container["command"], serde_json::json!(["sleep", "43200"]));
        // The API server's own types take it as it is.
        let typed: Pod = serde_json::from_value(pod).expect("a pod");
        let spec = typed.spec.unwrap();
        assert_eq!(spec.node_name.as_deref(), Some("worker-1"));
        assert_eq!(spec.host_pid, Some(true));
        assert_eq!(spec.containers[0].security_context.as_ref().unwrap().privileged, Some(true));
    }

    #[test]
    fn the_shell_enters_the_namespaces_of_the_first_process() {
        let command = command();
        assert_eq!(&command[..9], ["nsenter", "-t", "1", "-m", "-u", "-i", "-n", "-p", "--"]);
        assert_eq!(&command[9..11], ["sh", "-c"]);
        assert!(command[11].contains("exec bash -l") && command[11].ends_with("exec sh -l"));
    }

    #[test]
    fn options_fall_back_to_the_defaults() {
        assert_eq!(Options::from_settings("", "  "), Options::default());
        let own = Options::from_settings(" registry.local/tools:1 ", "ops");
        assert_eq!((own.image.as_str(), own.namespace.as_str()), ("registry.local/tools:1", "ops"));
        let pod = manifest("n", "p", &own);
        assert_eq!(pod["metadata"]["namespace"], "ops");
        assert_eq!(pod["spec"]["containers"][0]["image"], "registry.local/tools:1");
    }

    #[test]
    fn pod_names_are_valid_and_tell_shells_apart() {
        assert_eq!(pod_name("worker-1", "ab12c"), "plancia-node-shell-worker-1-ab12c");
        // Dots and capitals of a node's name are not a pod's.
        assert_eq!(
            pod_name("ip-10-0-0-1.eu-west-1.compute.Internal", "ab12c"),
            "plancia-node-shell-ip-10-0-0-1-eu-west-1-compute-internal-ab12c"
        );
        let long = pod_name(&"n".repeat(80), "ab12c");
        assert_eq!(long.len(), 63);
        assert!(long.ends_with("-ab12c"));
        let tag = fresh_tag();
        assert_eq!(tag.len(), 5);
        assert!(tag.chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()));
    }

    #[test]
    fn a_pod_that_cannot_pull_its_image_is_stuck() {
        let pod = |reason: &str| -> Pod {
            serde_json::from_value(serde_json::json!({
                "status": {"phase": "Pending", "containerStatuses": [{
                    "name": "shell", "image": "x", "imageID": "", "ready": false, "restartCount": 0,
                    "state": {"waiting": {"reason": reason, "message": "pull access denied"}},
                }]},
            }))
            .unwrap()
        };
        assert_eq!(stuck(&pod("ImagePullBackOff")).as_deref(), Some("ImagePullBackOff: pull access denied"));
        assert_eq!(stuck(&pod("ContainerCreating")), None);
        assert_eq!(stuck(&Pod::default()), None);
    }
}
