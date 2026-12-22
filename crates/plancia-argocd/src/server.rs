//! Argo CD's own API server, for the one thing the custom resources do
//! not say: what Argo CD wants of each resource of an Application beside
//! what the cluster has (see [`crate::diff`]).
//!
//! The server is a Service of the cluster ([`Server`], found by its
//! label). It is spoken to over one connection to a pod of it, carried
//! through the Kubernetes API server as a port-forward is, with no port
//! opened on this machine. It wants a login of its own ([`Login`]): a
//! token, or a username and password that are exchanged for one.
//!
//! The server presents a certificate made for its name inside the
//! cluster, usually one it signed itself, so the certificate cannot be
//! checked from here. The connection is to a pod the API server chose
//! for the Service, over the API server's own verified connection.

use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1::SendRequest;
use hyper_util::rt::TokioIo;
use plancia_core::ClusterSession;
use plancia_core::forward::{FoundService, Target};
pub use plancia_core::prometheus::{Login, Secret};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::diff::Managed;

/// The label Argo CD's manifests and its Helm chart both give the
/// Service of the API server.
pub const SERVER_LABELS: &str = "app.kubernetes.io/name=argocd-server";

/// The most an answer may weigh: the states of every resource of a
/// large Application, twice over.
const ANSWER_LIMIT: usize = 64 * 1024 * 1024;

/// How long one read may take, connection and login included.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// Where Argo CD's API server is: a Service and a port of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub namespace: String,
    pub service: String,
    pub port: u16,
}

impl Server {
    /// `argocd/argocd-server:443`.
    pub fn label(&self) -> String {
        format!("{}/{}:{}", self.namespace, self.service, self.port)
    }

    fn target(&self) -> Target {
        Target::service(self.namespace.clone(), self.service.clone())
    }
}

/// The API server among the Services that carry [`SERVER_LABELS`]: the
/// one in the namespace of the Application when there are several, and
/// of its ports the one named `https`, then `http`, then the first.
pub fn pick(found: &[FoundService], namespace: &str) -> Option<Server> {
    let service = found
        .iter()
        .filter(|service| !service.ports.is_empty())
        .min_by_key(|service| (service.namespace != namespace, service.namespace.clone(), service.name.clone()))?;
    let named = |name: &str| service.ports.iter().find(|(port, _)| port == name);
    let (_, port) = named("https").or_else(|| named("http")).unwrap_or(&service.ports[0]);
    Some(Server { namespace: service.namespace.clone(), service: service.name.clone(), port: *port })
}

/// Why the diff could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The cluster has no Service of Argo CD's API server.
    NoServer,
    /// Argo CD wants a login and none is kept for this cluster.
    LoginWanted,
    /// Argo CD refused the login that is kept.
    LoginRefused,
    /// The account may not read this Application. Argo CD says the same
    /// of an Application it does not know.
    Denied,
    Other(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::NoServer => f.write_str("Argo CD's API server was not found among the Services of the cluster"),
            Problem::LoginWanted => f.write_str("Argo CD asks for a login"),
            Problem::LoginRefused => f.write_str("Argo CD refused the login"),
            Problem::Denied => f.write_str("the Argo CD account may not read this Application"),
            Problem::Other(message) => f.write_str(message),
        }
    }
}

/// What a read learned that the next one need not learn again: whether
/// the server speaks TLS, and the token a username and password were
/// exchanged for. Kept in memory only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    tls: Option<bool>,
    token: Option<Secret>,
}

/// A way to open a connection to the server. The real one goes through
/// the cluster; tests connect to a server of their own.
pub trait Dial {
    type Io: AsyncRead + AsyncWrite + Unpin + Send + 'static;
    fn dial(&self) -> impl Future<Output = Result<Self::Io, String>> + Send;
}

/// The connection through the Kubernetes API server.
struct Through<'a> {
    session: &'a ClusterSession,
    server: &'a Server,
}

impl Dial for Through<'_> {
    type Io = plancia_core::forward::Tunnel;

    async fn dial(&self) -> Result<Self::Io, String> {
        self.session.tunnel(&self.server.target(), self.server.port).await.map_err(|err| err.to_string())
    }
}

/// Find Argo CD's API server in the cluster; `namespace` is where the
/// Application is, which wins among several.
pub async fn find(session: &ClusterSession, namespace: &str) -> Result<Server, Problem> {
    let found = session.services_labelled(SERVER_LABELS).await.map_err(|err| Problem::Other(err.to_string()))?;
    pick(&found, namespace).ok_or(Problem::NoServer)
}

/// Read what Argo CD holds of every resource of an Application: its
/// live state and the state Argo CD wants. Returns what was learned on
/// the way with it, for the next read.
pub async fn managed_resources(
    session: &ClusterSession,
    server: &Server,
    login: &Login,
    known: Known,
    namespace: &str,
    name: &str,
) -> Result<(Vec<Managed>, Known), Problem> {
    let dial = Through { session, server };
    match tokio::time::timeout(PATIENCE, managed_resources_over(&dial, login, known, namespace, name)).await {
        Ok(read) => read,
        Err(_) => Err(Problem::Other("Argo CD did not answer in time".to_string())),
    }
}

/// The same over any connection.
pub async fn managed_resources_over<D: Dial>(
    dial: &D,
    login: &Login,
    mut known: Known,
    namespace: &str,
    name: &str,
) -> Result<(Vec<Managed>, Known), Problem> {
    let other = Problem::Other;
    let tls = match known.tls {
        Some(tls) => tls,
        None => speaks_tls(dial).await.map_err(other)?,
    };
    known.tls = Some(tls);
    let mut line = Line::open(dial, tls).await.map_err(other)?;
    let path = format!("/api/v1/applications/{}/managed-resources?appNamespace={}", escape(name), escape(namespace));
    // A token from an earlier login may have run out: one more try with
    // a new one.
    for fresh in [false, true] {
        let token = match (login, &known.token) {
            (Login::None, _) => None,
            (Login::Bearer { token }, _) => Some(token.clone()),
            (Login::Basic { .. }, Some(token)) if !fresh => Some(token.clone()),
            (Login::Basic { username, password }, _) => {
                let token = line.log_in(username, password).await?;
                known.token = Some(token.clone());
                Some(token)
            }
        };
        let (status, body) = line.send(http::Method::GET, &path, token.as_ref(), None).await.map_err(other)?;
        let exchanged = matches!(login, Login::Basic { .. });
        return match status {
            200 => {
                let answer: Value = serde_json::from_slice(&body)
                    .map_err(|err| Problem::Other(format!("Argo CD's answer could not be read: {err}")))?;
                Ok((crate::diff::managed(&answer), known))
            }
            401 if exchanged && !fresh => {
                known.token = None;
                continue;
            }
            401 if token.is_none() => Err(Problem::LoginWanted),
            401 => Err(Problem::LoginRefused),
            // Without a login an Argo CD that lets anyone in read-only
            // answers this for what anyone may not read.
            403 if token.is_none() => Err(Problem::LoginWanted),
            403 => Err(Problem::Denied),
            code => Err(Problem::Other(refusal(code, &body))),
        };
    }
    Err(Problem::LoginRefused)
}

/// Whether the server speaks TLS: one that does answers a plain request
/// with a redirect to `https`, or not at all; one that was started
/// without TLS (behind an ingress that ends it) answers it.
async fn speaks_tls<D: Dial>(dial: &D) -> Result<bool, String> {
    let Ok(mut line) = Line::open(dial, false).await else { return Ok(true) };
    match line.send(http::Method::GET, "/api/version", None, None).await {
        Ok((200, _)) => Ok(false),
        _ => Ok(true),
    }
}

/// What Argo CD said when it refused, in a sentence.
fn refusal(code: u16, body: &[u8]) -> String {
    let said = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|answer| answer.get("message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    match said.as_str() {
        "" => format!("Argo CD answered {code}"),
        said => format!("Argo CD answered {code}: {said}"),
    }
}

/// A part of a path or a query, with everything but letters, digits and
/// `-._~` escaped.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => escaped.push(byte as char),
            other => escaped.push_str(&format!("%{other:02X}")),
        }
    }
    escaped
}

/// An open connection that speaks HTTP.
struct Line {
    sender: SendRequest<Full<Bytes>>,
}

impl Line {
    async fn open<D: Dial>(dial: &D, tls: bool) -> Result<Self, String> {
        let io = dial.dial().await?;
        let sender = if tls {
            let name = tokio_rustls::rustls::pki_types::ServerName::try_from("argocd-server")
                .map_err(|err| err.to_string())?;
            let secured = tokio_rustls::TlsConnector::from(unchecked())
                .connect(name, io)
                .await
                .map_err(|err| format!("the connection to Argo CD could not be secured: {err}"))?;
            handshake(secured).await?
        } else {
            handshake(io).await?
        };
        Ok(Self { sender })
    }

    /// Send a request and read the whole answer: its status and body.
    async fn send(
        &mut self,
        method: http::Method,
        path: &str,
        token: Option<&Secret>,
        body: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), String> {
        let mut request = http::Request::builder()
            .method(method)
            .uri(path)
            .header(http::header::HOST, "argocd-server")
            .header(http::header::ACCEPT, "application/json");
        if let Some(token) = token {
            let mut value = http::HeaderValue::from_str(&format!("Bearer {}", token.expose().trim()))
                .map_err(|_| "the token has letters a header cannot carry".to_string())?;
            value.set_sensitive(true);
            request = request.header(http::header::AUTHORIZATION, value);
        }
        if body.is_some() {
            request = request.header(http::header::CONTENT_TYPE, "application/json");
        }
        let request = request.body(Full::new(Bytes::from(body.unwrap_or_default()))).map_err(|err| err.to_string())?;
        let failed = |err: hyper::Error| format!("Argo CD's API server did not answer: {err}");
        self.sender.ready().await.map_err(failed)?;
        let answer = self.sender.send_request(request).await.map_err(failed)?;
        let status = answer.status().as_u16();
        let body = Limited::new(answer.into_body(), ANSWER_LIMIT)
            .collect()
            .await
            .map_err(|err| format!("Argo CD's answer could not be read: {err}"))?;
        Ok((status, body.to_bytes().to_vec()))
    }

    /// Exchange a username and password for a token.
    async fn log_in(&mut self, username: &str, password: &Secret) -> Result<Secret, Problem> {
        let body = serde_json::json!({"username": username, "password": password.expose()}).to_string().into_bytes();
        let (status, answer) =
            self.send(http::Method::POST, "/api/v1/session", None, Some(body)).await.map_err(Problem::Other)?;
        match status {
            200 => serde_json::from_slice::<Value>(&answer)
                .ok()
                .and_then(|answer| answer.get("token").and_then(Value::as_str).map(Secret::new))
                .ok_or_else(|| Problem::Other("Argo CD gave no token for the login".to_string())),
            401 | 403 => Err(Problem::LoginRefused),
            code => Err(Problem::Other(refusal(code, &answer))),
        }
    }
}

async fn handshake<Io>(io: Io) -> Result<SendRequest<Full<Bytes>>, String>
where
    Io: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io))
        .await
        .map_err(|err| format!("Argo CD's API server did not answer: {err}"))?;
    // The connection is driven until both ends are done with it.
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(sender)
}

/// TLS that takes the certificate the server shows: see the module.
fn unchecked() -> Arc<tokio_rustls::rustls::ClientConfig> {
    use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use tokio_rustls::rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
    use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};

    #[derive(Debug)]
    struct AnyCertificate(Arc<CryptoProvider>);

    impl ServerCertVerifier for AnyCertificate {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    // ring, as for the connection to the cluster itself; rustls marks it
    // deprecated for want of post-quantum key exchange.
    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
        .with_no_client_auth();
    Arc::new(config)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    fn service(namespace: &str, name: &str, ports: &[(&str, u16)]) -> FoundService {
        FoundService {
            namespace: namespace.to_string(),
            name: name.to_string(),
            ports: ports.iter().map(|(name, port)| (name.to_string(), *port)).collect(),
        }
    }

    #[test]
    fn the_server_is_picked_by_namespace_and_port_name() {
        let found = [
            service("argocd", "argocd-server", &[("http", 80), ("https", 443)]),
            service("tools", "cd-argocd-server", &[("http", 8080)]),
            service("empty", "argocd-server", &[]),
        ];
        let picked = pick(&found, "argocd").unwrap();
        assert_eq!(picked.label(), "argocd/argocd-server:443");
        assert_eq!(pick(&found, "tools").unwrap().label(), "tools/cd-argocd-server:8080");
        // An Application in a namespace of its own: the first by name.
        assert_eq!(pick(&found, "teams").unwrap().label(), "argocd/argocd-server:443");
        assert_eq!(pick(&[], "argocd"), None);
        assert_eq!(pick(&found[2..], "empty"), None);
        assert_eq!(escape("shop/a b"), "shop%2Fa%20b");
    }

    /// A stand-in for Argo CD's API server without TLS: it knows one
    /// account and one Application, and notes what it was asked.
    struct FakeArgo {
        port: u16,
        asked: Arc<Mutex<Vec<String>>>,
    }

    const TOKEN: &str = "token-1";

    impl FakeArgo {
        async fn start(anonymous: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let asked = Arc::new(Mutex::new(Vec::new()));
            let notes = asked.clone();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let notes = notes.clone();
                    tokio::spawn(async move {
                        let mut held = Vec::new();
                        loop {
                            // One request: the head, then as much body as it announces.
                            let head_end = loop {
                                if let Some(at) = held.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break at + 4;
                                }
                                let mut chunk = [0u8; 4096];
                                match stream.read(&mut chunk).await {
                                    Ok(0) | Err(_) => return,
                                    Ok(read) => held.extend_from_slice(&chunk[..read]),
                                }
                            };
                            let head = String::from_utf8_lossy(&held[..head_end]).to_string();
                            let length: usize = head
                                .lines()
                                .find_map(|line| {
                                    line.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok()
                                })
                                .unwrap_or(0);
                            while held.len() < head_end + length {
                                let mut chunk = [0u8; 4096];
                                match stream.read(&mut chunk).await {
                                    Ok(0) | Err(_) => return,
                                    Ok(read) => held.extend_from_slice(&chunk[..read]),
                                }
                            }
                            let body = String::from_utf8_lossy(&held[head_end..head_end + length]).to_string();
                            held.drain(..head_end + length);
                            let first = head.lines().next().unwrap_or_default().to_string();
                            let token = head
                                .lines()
                                .filter(|line| line.to_lowercase().starts_with("authorization: bearer "))
                                .map(|line| line["authorization: bearer ".len()..].to_string())
                                .next();
                            notes.lock().unwrap().push(first.clone());
                            let allowed = anonymous || token.as_deref() == Some(TOKEN);
                            let (status, answer) = if first.starts_with("GET /api/version") {
                                ("200 OK", r#"{"Version":"v3.6.7"}"#.to_string())
                            } else if first.starts_with("POST /api/v1/session") {
                                if body.contains(r#""password":"open sesame""#) && body.contains(r#""username":"ada""#)
                                {
                                    ("200 OK", format!(r#"{{"token":"{TOKEN}"}}"#))
                                } else {
                                    ("401 Unauthorized", r#"{"message":"Invalid username or password"}"#.to_string())
                                }
                            } else if !allowed && token.is_some() {
                                ("401 Unauthorized", r#"{"message":"invalid session"}"#.to_string())
                            } else if !allowed {
                                ("401 Unauthorized", r#"{"message":"no session information"}"#.to_string())
                            } else if first
                                .starts_with("GET /api/v1/applications/shop/managed-resources?appNamespace=argocd ")
                            {
                                let live = r#"{\"kind\":\"ConfigMap\",\"data\":{\"mode\":\"slow\"}}"#;
                                let wanted = r#"{\"kind\":\"ConfigMap\",\"data\":{\"mode\":\"fast\"}}"#;
                                let item = format!(
                                    r#"{{"kind":"ConfigMap","namespace":"shop","name":"settings","normalizedLiveState":"{live}","predictedLiveState":"{wanted}","modified":true}}"#
                                );
                                ("200 OK", format!(r#"{{"items":[{item}]}}"#))
                            } else {
                                ("403 Forbidden", r#"{"message":"permission denied"}"#.to_string())
                            };
                            let reply = format!(
                                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{answer}",
                                answer.len()
                            );
                            if stream.write_all(reply.as_bytes()).await.is_err() {
                                return;
                            }
                        }
                    });
                }
            });
            Self { port, asked }
        }

        fn asked(&self) -> Vec<String> {
            let asked = self.asked.lock().unwrap();
            asked.iter().map(|line| line.trim_end_matches(" HTTP/1.1").to_string()).collect()
        }
    }

    impl Dial for FakeArgo {
        type Io = TcpStream;

        async fn dial(&self) -> Result<TcpStream, String> {
            TcpStream::connect(("127.0.0.1", self.port)).await.map_err(|err| err.to_string())
        }
    }

    fn basic(password: &str) -> Login {
        Login::Basic { username: "ada".into(), password: Secret::new(password) }
    }

    #[tokio::test]
    async fn a_username_and_password_are_exchanged_once_and_the_token_is_kept() {
        let argo = FakeArgo::start(false).await;
        let read = managed_resources_over(&argo, &basic("open sesame"), Known::default(), "argocd", "shop").await;
        let (managed, known) = read.unwrap();
        assert_eq!(managed.len(), 1);
        assert_eq!((managed[0].kind.as_str(), managed[0].name.as_str()), ("ConfigMap", "settings"));
        assert_eq!(known.tls, Some(false));
        let path = "GET /api/v1/applications/shop/managed-resources?appNamespace=argocd";
        assert_eq!(argo.asked(), ["GET /api/version", "POST /api/v1/session", path]);
        // The next read neither probes nor logs in again.
        let again = managed_resources_over(&argo, &basic("open sesame"), known.clone(), "argocd", "shop").await;
        assert_eq!(again.unwrap().1, known);
        assert_eq!(argo.asked().len(), 4);
        // A token that ran out is replaced by a new login, once.
        let stale = Known { tls: Some(false), token: Some(Secret::new("old")) };
        let renewed = managed_resources_over(&argo, &basic("open sesame"), stale, "argocd", "shop").await;
        assert_eq!(renewed.unwrap().1, known);
        assert_eq!(argo.asked()[4..], [path, "POST /api/v1/session", path]);
        // Nothing that was printed for debugging holds the token.
        assert!(!format!("{known:?}").contains(TOKEN));
    }

    #[tokio::test]
    async fn what_argo_refuses_is_told_apart() {
        let argo = FakeArgo::start(false).await;
        let read = async |login: Login, name: &'static str| {
            managed_resources_over(&argo, &login, Known::default(), "argocd", name).await.map(|(managed, _)| managed)
        };
        assert_eq!(read(Login::None, "shop").await, Err(Problem::LoginWanted));
        assert_eq!(read(basic("wrong"), "shop").await, Err(Problem::LoginRefused));
        assert_eq!(read(Login::Bearer { token: Secret::new("nope") }, "shop").await, Err(Problem::LoginRefused));
        let token = Login::Bearer { token: Secret::new(TOKEN) };
        assert_eq!(read(token.clone(), "shop").await.unwrap().len(), 1);
        assert_eq!(read(token, "other").await, Err(Problem::Denied));
        // An Argo CD that lets anyone read needs no login.
        let open = FakeArgo::start(true).await;
        let read = managed_resources_over(&open, &Login::None, Known::default(), "argocd", "shop").await;
        assert_eq!(read.unwrap().0.len(), 1);
        assert_eq!(Problem::LoginWanted.to_string(), "Argo CD asks for a login");
    }
}
