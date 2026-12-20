//! A shell in a container: a command run through the API server with a
//! terminal attached, as `kubectl exec -it` does.

use std::pin::Pin;

use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, AttachParams, AttachedProcess, TerminalSize};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, bounded, classify};

/// What to run when no command is given: bash where the image has it,
/// else whatever `sh` is.
pub const DEFAULT_SHELL: [&str; 3] = ["sh", "-c", "command -v bash >/dev/null 2>&1 && exec bash || exec sh"];

/// A command running in a container with a terminal.
pub struct Shell {
    /// What is typed goes here.
    pub stdin: Pin<Box<dyn AsyncWrite + Send>>,
    /// What the command writes, standard error included, comes from here.
    pub stdout: Pin<Box<dyn AsyncRead + Send>>,
    resize: Option<futures::channel::mpsc::Sender<TerminalSize>>,
    process: AttachedProcess,
}

impl Shell {
    /// Tell the command how large the terminal is, in characters.
    pub async fn resize(&mut self, columns: u16, rows: u16) {
        use futures::SinkExt;
        if let Some(resize) = &mut self.resize {
            let _ = resize.send(TerminalSize { width: columns, height: rows }).await;
        }
    }

    /// Wait for the command to end. `Err` carries what the server said
    /// when it did not end well (a non-zero exit code among them).
    pub async fn wait(mut self) -> Result<(), String> {
        let status = self.process.take_status();
        drop(self.stdin);
        let joined = self.process.join().await;
        match status {
            Some(status) => match status.await {
                Some(status) if status.status.as_deref() == Some("Failure") => {
                    Err(status.message.unwrap_or_else(|| "the command failed".to_string()))
                }
                _ => joined.map_err(|err| err.to_string()),
            },
            None => joined.map_err(|err| err.to_string()),
        }
    }
}

impl ClusterSession {
    /// Run `command` in a container of a pod with a terminal attached.
    pub async fn shell(&self, pod: &ObjKey, container: &str, command: &[String]) -> Result<Shell, SessionError> {
        let api: Api<Pod> = match &pod.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::default_namespaced(self.client.clone()),
        };
        let action = format!("open a shell in {container} of {pod}");
        // A shell can change anything in its container.
        self.gate.allow(&action)?;
        let params = AttachParams::interactive_tty().container(container);
        let mut process = bounded(&self.server, self.options.request_timeout, api.exec(&pod.name, command, &params))
            .await?
            .map_err(|err| classify(err, &self.server, &action))?;
        let missing = || SessionError::Other { action: action.clone(), message: "the server gave no terminal".into() };
        let stdin = process.stdin().ok_or_else(missing)?;
        let stdout = process.stdout().ok_or_else(missing)?;
        Ok(Shell { stdin: Box::pin(stdin), stdout: Box::pin(stdout), resize: process.terminal_size(), process })
    }
}
