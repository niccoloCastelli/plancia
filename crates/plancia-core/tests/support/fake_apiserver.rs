//! A tiny stand-in for a Kubernetes API server, for tests: plain HTTP on a
//! local port, answering `GET /version` and `GET /api/v1/namespaces` and
//! nothing else. It lets the happy path run without a cluster.
//!
//! Shared by the tests of `plancia-core` and `plancia` through `#[path]`.

#![allow(dead_code)]

use std::path::PathBuf;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const VERSION: &str = "v1.34.1-fake";
pub const CONTEXT: &str = "fake";

/// What the server should answer.
#[derive(Debug, Clone, Default)]
pub struct Behaviour {
    /// `(name, phase)` of each namespace, in the order served.
    pub namespaces: Vec<(String, String)>,
    /// Answer `/version` with 401.
    pub reject_credentials: bool,
    /// Answer the namespace list with 403.
    pub forbid_namespaces: bool,
}

impl Behaviour {
    pub fn with_namespaces(names: &[(&str, &str)]) -> Self {
        Self { namespaces: names.iter().map(|(n, p)| (n.to_string(), p.to_string())).collect(), ..Self::default() }
    }
}

pub struct FakeApiServer {
    pub url: String,
    dir: tempfile::TempDir,
    task: tokio::task::JoinHandle<()>,
}

impl FakeApiServer {
    /// Start serving on a free local port. Must be called inside a tokio
    /// runtime, which has to stay alive for as long as the server is used.
    pub async fn start(behaviour: Behaviour) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
        let url = format!("http://{}", listener.local_addr().expect("local address"));
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, behaviour.clone()));
            }
        });
        let dir = tempfile::tempdir().expect("temporary directory");
        let kubeconfig = format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: {CONTEXT}\n\
             clusters:\n  - name: fake-cluster\n    cluster:\n      server: {url}\n\
             contexts:\n  - name: {CONTEXT}\n    context:\n      cluster: fake-cluster\n      user: tester\n      namespace: team-a\n\
             users:\n  - name: tester\n    user:\n      token: placeholder-token-tester\n"
        );
        std::fs::write(dir.path().join("config"), kubeconfig).expect("write the kubeconfig");
        Self { url, dir, task }
    }

    /// A kubeconfig file with one context, [`CONTEXT`], pointing at this server.
    pub fn kubeconfig(&self) -> PathBuf {
        self.dir.path().join("config")
    }
}

impl Drop for FakeApiServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(mut socket: TcpStream, behaviour: Behaviour) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 2048];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buffer[..n]),
        }
    }
    let head = String::from_utf8_lossy(&request);
    let mut parts = head.lines().next().unwrap_or_default().split_whitespace();
    let (method, target) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let path = target.split('?').next().unwrap_or_default();

    let (status, body) = match (method, path) {
        ("GET", "/version") if behaviour.reject_credentials => (401, failure(401, "Unauthorized", "Unauthorized")),
        ("GET", "/version") => (
            200,
            format!(
                "{{\"major\":\"1\",\"minor\":\"34\",\"gitVersion\":\"{VERSION}\",\"gitCommit\":\"0\",\
                 \"gitTreeState\":\"clean\",\"buildDate\":\"2026-01-01T00:00:00Z\",\"goVersion\":\"go1.25\",\
                 \"compiler\":\"gc\",\"platform\":\"linux/amd64\"}}"
            ),
        ),
        ("GET", "/api/v1/namespaces") if behaviour.forbid_namespaces => (
            403,
            failure(
                403,
                "Forbidden",
                "namespaces is forbidden: User \\\"tester\\\" cannot list resource \\\"namespaces\\\"",
            ),
        ),
        ("GET", "/api/v1/namespaces") => {
            let items: Vec<String> = behaviour
                .namespaces
                .iter()
                .map(|(name, phase)| {
                    format!("{{\"metadata\":{{\"name\":\"{name}\"}},\"status\":{{\"phase\":\"{phase}\"}}}}")
                })
                .collect();
            (
                200,
                format!(
                    "{{\"kind\":\"NamespaceList\",\"apiVersion\":\"v1\",\"metadata\":{{\"resourceVersion\":\"1\"}},\"items\":[{}]}}",
                    items.join(",")
                ),
            )
        }
        // Anything that is not a read of these two paths is a test bug.
        _ => (
            405,
            failure(405, "MethodNotAllowed", "the fake server only serves GET /version and GET /api/v1/namespaces"),
        ),
    };
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;
}

fn failure(code: u16, reason: &str, message: &str) -> String {
    format!(
        "{{\"kind\":\"Status\",\"apiVersion\":\"v1\",\"metadata\":{{}},\"status\":\"Failure\",\
         \"message\":\"{message}\",\"reason\":\"{reason}\",\"code\":{code}}}"
    )
}
