//! A session with one cluster: a client for a kubeconfig context, checked
//! against the server at connect time.

use std::time::Duration;

use k8s_openapi::api::core::v1::Namespace;
use kube::api::{Api, DynamicObject, ListParams};
use kube::config::{KubeConfigOptions, KubeconfigError};
use kube::{Client, Config};

use crate::catalog::Catalog;
use crate::discovery::{self, ApiCatalog, ResourceKind};
use crate::gate::Gate;
use crate::kubeconfig::error_chain;
use crate::object::ObjKey;
use crate::store::{ResourceStore, StoreOptions};
use crate::view::{PrinterColumn, printer_columns};

/// Time limits for talking to a cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectOptions {
    /// Limit for opening the TCP and TLS connection.
    pub connect_timeout: Duration,
    /// Limit for one request, from sending it to the full response.
    pub request_timeout: Duration,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self { connect_timeout: Duration::from_secs(5), request_timeout: Duration::from_secs(15) }
    }
}

/// Why a session could not be opened or a request failed. `Display` is a
/// sentence for the user; it never includes credentials.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("context \"{0}\" is not in the kubeconfig")]
    UnknownContext(String),
    /// The kubeconfig entry cannot be used: missing cluster or user,
    /// unreadable certificate, bad URL.
    #[error("kubeconfig problem for context \"{context}\": {message}")]
    Config { context: String, message: String },
    #[error("timed out after {} s waiting for {server}", .after.as_secs())]
    Timeout { server: String, after: Duration },
    /// No answer from the server: refused, DNS, TLS, proxy.
    #[error("cannot reach {server}: {message}")]
    Unreachable { server: String, message: String },
    /// The server did not accept the credentials (HTTP 401).
    #[error("the server rejected the credentials for this context (401 Unauthorized){}", detail(.message))]
    Unauthorized { message: String },
    /// The credentials are valid but may not do this (HTTP 403).
    #[error("not allowed to {action} (403 Forbidden){}", detail(.message))]
    Forbidden { action: String, message: String },
    /// Any other error status from the API server.
    #[error("the server answered {code} while trying to {action}{}", detail(.message))]
    Api { action: String, code: u16, message: String },
    #[error("could not {action}: {message}")]
    Other { action: String, message: String },
    /// The command the kubeconfig names to log in to the cluster (an exec
    /// plugin) could not be started; `message` says why.
    #[error(
        "the login command \"{command}\" that the kubeconfig names for this cluster could not be started: {message}"
    )]
    LoginCommand { command: String, message: String },
    /// The user made this cluster read-only in Plancia: nothing was sent.
    #[error("could not {action}: this cluster is read-only in Plancia, so nothing was changed")]
    ReadOnly { action: String },
}

fn detail(message: &str) -> String {
    if message.is_empty() { String::new() } else { format!(": {message}") }
}

/// The API server's version, from `GET /version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerVersion {
    /// e.g. `v1.34.1` or `v1.33.4+k3s1`.
    pub git_version: String,
    pub major: String,
    pub minor: String,
    /// e.g. `linux/amd64`.
    pub platform: String,
}

impl std::fmt::Display for ServerVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.git_version)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NamespacePhase {
    Active,
    Terminating,
    Unknown,
}

impl NamespacePhase {
    pub fn label(self) -> &'static str {
        match self {
            NamespacePhase::Active => "Active",
            NamespacePhase::Terminating => "Terminating",
            NamespacePhase::Unknown => "Unknown",
        }
    }
}

/// An event about an object, as the side panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectEvent {
    /// Type `Warning`; anything else is normal.
    pub warning: bool,
    pub reason: String,
    pub message: String,
    /// How many times it happened.
    pub count: i32,
    /// When it last happened, in Unix seconds.
    pub last_seen: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamespaceInfo {
    pub name: String,
    pub phase: NamespacePhase,
}

/// An open connection to one cluster. Cloning is cheap and shares the
/// connection pool; dropping the last clone closes it.
#[derive(Clone)]
pub struct ClusterSession {
    context: String,
    pub(crate) server: String,
    version: ServerVersion,
    pub(crate) options: ConnectOptions,
    pub(crate) client: Client,
    /// The tokio runtime the session was opened on; watches run there.
    pub(crate) runtime: tokio::runtime::Handle,
    /// What every change asks first; shut for a read-only cluster.
    pub(crate) gate: Gate,
}

impl std::fmt::Debug for ClusterSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClusterSession")
            .field("context", &self.context)
            .field("server", &self.server)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl ClusterSession {
    /// Open a session for `context` and ask the server for its version, so
    /// a session that exists is known to have worked once.
    ///
    /// Kubeconfig exec plugins and OIDC are honoured through kube. An exec
    /// plugin runs as a child process and may block its thread while it
    /// does, so run this on a multi-threaded runtime (never the UI thread).
    pub async fn connect(catalog: &Catalog, context: &str, options: ConnectOptions) -> Result<Self, SessionError> {
        let entry = catalog.get(context).ok_or_else(|| SessionError::UnknownContext(context.to_string()))?;
        let mut kubeconfig = (*catalog.kubeconfig()).clone();
        // Started from the desktop, Plancia has not the PATH of a
        // terminal: the login command is looked for in the shell's.
        let search = crate::shell_env::search_path();
        if let Some(path) = crate::shell_env::path() {
            lend_path(&mut kubeconfig, &path);
        }
        let login = login_command(&kubeconfig, context);
        let kube_options = KubeConfigOptions { context: Some(context.to_string()), ..Default::default() };
        let mut config = Config::from_custom_kubeconfig(kubeconfig, &kube_options)
            .await
            .map_err(|err| config_error(context, &err))?;
        config.connect_timeout = Some(options.connect_timeout);
        // No read timeout on the client: it would also cut the long-lived
        // streams (watch, logs, exec) that share it. Each request made here
        // is bounded by `request_timeout` instead.
        config.read_timeout = None;
        let server = entry.server.clone().unwrap_or_else(|| config.cluster_url.to_string());

        let client = Client::try_from(config).map_err(|err| {
            login_error(&err, login.as_ref(), search.as_deref())
                .unwrap_or_else(|| classify(err, &server, "set up the client"))
        })?;
        let info = bounded(&server, options.request_timeout, client.apiserver_version())
            .await?
            .map_err(|err| classify(err, &server, "read the server version"))?;
        let version = ServerVersion {
            git_version: info.git_version,
            major: info.major,
            minor: info.minor,
            platform: info.platform,
        };
        let runtime = tokio::runtime::Handle::current();
        Ok(Self { context: context.to_string(), server, version, options, client, runtime, gate: Gate::default() })
    }

    pub fn context(&self) -> &str {
        &self.context
    }

    /// The API server URL.
    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn version(&self) -> &ServerVersion {
        &self.version
    }

    /// The gate the session's changes pass. Clones of the session share
    /// it, and so does whoever keeps a clone of the gate.
    pub fn gate(&self) -> &Gate {
        &self.gate
    }

    /// The same session behind this gate: the one the application keeps
    /// for the cluster and shuts when the cluster is made read-only.
    pub fn behind(mut self, gate: Gate) -> Self {
        self.gate = gate;
        self
    }

    /// The underlying client, for the resource engine.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The cluster's namespaces, sorted by name.
    pub async fn namespaces(&self) -> Result<Vec<NamespaceInfo>, SessionError> {
        let api: Api<Namespace> = Api::all(self.client.clone());
        let params = ListParams::default();
        let list = bounded(&self.server, self.options.request_timeout, api.list(&params))
            .await?
            .map_err(|err| classify(err, &self.server, "list namespaces"))?;
        let mut namespaces: Vec<NamespaceInfo> = list
            .items
            .into_iter()
            .map(|ns| NamespaceInfo {
                name: ns.metadata.name.unwrap_or_default(),
                phase: match ns.status.and_then(|s| s.phase).as_deref() {
                    Some("Active") => NamespacePhase::Active,
                    Some("Terminating") => NamespacePhase::Terminating,
                    _ => NamespacePhase::Unknown,
                },
            })
            .collect();
        namespaces.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(namespaces)
    }

    /// Ask the server which kinds it serves ([`ApiCatalog`]).
    pub async fn discover(&self) -> Result<ApiCatalog, SessionError> {
        bounded(&self.server, self.options.request_timeout, discovery::discover(&self.client))
            .await?
            .map_err(|err| classify(err, &self.server, "discover the API"))
    }

    /// A resource store for this cluster. Each call makes a new, empty
    /// store; keep one per open cluster.
    pub fn store(&self, options: StoreOptions) -> ResourceStore {
        ResourceStore::new(self.client.clone(), self.runtime.clone(), options)
    }

    /// Read one object in full.
    pub async fn fetch(&self, kind: &ResourceKind, key: &ObjKey) -> Result<DynamicObject, SessionError> {
        let resource = kind.api_resource();
        let api: Api<DynamicObject> = match &key.namespace {
            Some(namespace) if kind.namespaced => Api::namespaced_with(self.client.clone(), namespace, &resource),
            _ => Api::all_with(self.client.clone(), &resource),
        };
        let action = format!("read {} {key}", kind.kind);
        let mut object = bounded(&self.server, self.options.request_timeout, api.get(&key.name))
            .await?
            .map_err(|err| classify(err, &self.server, &action))?;
        object.metadata.managed_fields = None;
        Ok(object)
    }

    /// The events about one object, newest first. They live in the object's
    /// namespace, or for a cluster-scoped object wherever they were written.
    pub async fn events_for(&self, kind: &ResourceKind, key: &ObjKey) -> Result<Vec<ObjectEvent>, SessionError> {
        use k8s_openapi::api::core::v1::Event;
        let api: Api<Event> = match &key.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::all(self.client.clone()),
        };
        let selector = format!("involvedObject.kind={},involvedObject.name={}", kind.kind, key.name);
        let action = format!("read the events of {} {key}", kind.kind);
        let list =
            bounded(&self.server, self.options.request_timeout, api.list(&ListParams::default().fields(&selector)))
                .await?
                .map_err(|err| classify(err, &self.server, &action))?;
        let seconds = |time: &k8s_openapi::apimachinery::pkg::apis::meta::v1::Time| time.0.as_second();
        let mut events: Vec<ObjectEvent> = list
            .items
            .into_iter()
            .map(|event| ObjectEvent {
                warning: event.type_.as_deref() == Some("Warning"),
                reason: event.reason.unwrap_or_default(),
                message: event.message.unwrap_or_default(),
                count: event.series.as_ref().and_then(|series| series.count).or(event.count).unwrap_or(1),
                last_seen: event
                    .series
                    .as_ref()
                    .and_then(|series| series.last_observed_time.as_ref().map(|time| time.0.as_second()))
                    .or(event.last_timestamp.as_ref().map(seconds))
                    .or(event.event_time.as_ref().map(|time| time.0.as_second()))
                    .or(event.metadata.creation_timestamp.as_ref().map(seconds)),
            })
            .collect();
        events.sort_by_key(|event| std::cmp::Reverse(event.last_seen));
        Ok(events)
    }

    /// The printer columns the CustomResourceDefinition of `kind` declares
    /// for the served version. Empty for built-in kinds, without a request.
    pub async fn printer_columns(&self, kind: &ResourceKind) -> Result<Vec<PrinterColumn>, SessionError> {
        if !kind.custom {
            return Ok(Vec::new());
        }
        let definitions = ResourceKind::new(
            "apiextensions.k8s.io",
            "v1",
            "CustomResourceDefinition",
            "customresourcedefinitions",
            false,
        );
        let crd = self.fetch(&definitions, &ObjKey::new(None, &kind.id())).await?;
        Ok(printer_columns(&crd, &kind.version))
    }
}

pub(crate) async fn bounded<T>(server: &str, limit: Duration, fut: impl Future<Output = T>) -> Result<T, SessionError> {
    tokio::time::timeout(limit, fut)
        .await
        .map_err(|_| SessionError::Timeout { server: server.to_string(), after: limit })
}

fn config_error(context: &str, err: &KubeconfigError) -> SessionError {
    SessionError::Config { context: context.to_string(), message: error_chain(err) }
}

/// Give `path` as the `PATH` of every login command of `kubeconfig`
/// that does not set its own. The command is looked for in it too.
fn lend_path(kubeconfig: &mut kube::config::Kubeconfig, path: &std::ffi::OsStr) {
    let Some(path) = path.to_str() else { return };
    let commands = kubeconfig.auth_infos.iter_mut().filter_map(|user| user.auth_info.as_mut()?.exec.as_mut());
    for exec in commands {
        let env = exec.env.get_or_insert_default();
        if !env.iter().any(|variable| variable.get("name").is_some_and(|name| name == "PATH")) {
            env.push([("name".to_string(), "PATH".to_string()), ("value".to_string(), path.to_string())].into());
        }
    }
}

/// The login command of the user of `context`, and the kubeconfig's
/// hint on how to install it.
fn login_command(kubeconfig: &kube::config::Kubeconfig, context: &str) -> Option<(String, Option<String>)> {
    let user = kubeconfig.contexts.iter().find(|named| named.name == context)?.context.as_ref()?.user.as_ref()?;
    let exec = kubeconfig.auth_infos.iter().find(|named| &named.name == user)?.auth_info.as_ref()?.exec.as_ref()?;
    Some((exec.command.clone()?, exec.install_hint.clone()))
}

/// The error of a login command that could not be started, which names
/// the command and where it was looked for; kube's own names neither.
fn login_error(
    err: &kube::Error,
    login: Option<&(String, Option<String>)>,
    search: Option<&std::ffi::OsStr>,
) -> Option<SessionError> {
    let kube::Error::Auth(kube::client::AuthError::AuthExecStart(start)) = err else { return None };
    let (command, hint) = login?;
    let mut message = match (start.kind(), search) {
        // A name with a slash is a file, not something to look for.
        (std::io::ErrorKind::NotFound, Some(search)) if !command.contains('/') => {
            format!("it was not found in {}", search.to_string_lossy())
        }
        _ => start.to_string(),
    };
    if let Some(hint) = hint.as_deref().map(str::trim).filter(|hint| !hint.is_empty()) {
        message = format!("{message}. {hint}");
    }
    Some(SessionError::LoginCommand { command: command.clone(), message })
}

pub(crate) fn classify(err: kube::Error, server: &str, action: &str) -> SessionError {
    match &err {
        kube::Error::Api(status) => {
            let message = status.message.clone();
            match status.code {
                401 => SessionError::Unauthorized { message },
                403 => SessionError::Forbidden { action: action.to_string(), message },
                code => SessionError::Api { action: action.to_string(), code, message },
            }
        }
        kube::Error::HyperError(_) | kube::Error::Service(_) => {
            SessionError::Unreachable { server: server.to_string(), message: root_cause(&err) }
        }
        other => SessionError::Other { action: action.to_string(), message: error_chain(other) },
    }
}

/// A client error as a sentence for the user, where the server is known
/// from the context (a watch of an open cluster).
pub(crate) fn describe(err: &kube::Error, action: &str) -> String {
    match err {
        kube::Error::Api(status) => {
            let message = status.message.clone();
            match status.code {
                401 => SessionError::Unauthorized { message },
                403 => SessionError::Forbidden { action: action.to_string(), message },
                code => SessionError::Api { action: action.to_string(), code, message },
            }
            .to_string()
        }
        kube::Error::HyperError(_) | kube::Error::Service(_) => {
            format!("could not {action}: {}", root_cause(err))
        }
        other => format!("could not {action}: {}", error_chain(other)),
    }
}

/// The innermost error of a transport failure, which is the part that says
/// what happened ("Connection refused", "certificate has expired"); the
/// outer layers only say "client error (Connect)".
fn root_cause(err: &dyn std::error::Error) -> String {
    let mut current = err;
    while let Some(source) = current.source() {
        current = source;
    }
    let text = current.to_string();
    // "Connection refused (os error 111)" reads better without the errno.
    match text.split_once(" (os error") {
        Some((head, _)) => head.to_string(),
        None => text,
    }
}

#[cfg(test)]
mod login_tests {
    use super::*;
    use kube::config::Kubeconfig;

    const CONFIG: &str = "\
apiVersion: v1
kind: Config
contexts:
- name: work
  context: {cluster: work, user: cloud}
- name: home
  context: {cluster: home, user: plain}
users:
- name: cloud
  user:
    exec:
      apiVersion: client.authentication.k8s.io/v1
      command: cloud-login
      installHint: Install it with the cloud SDK
- name: own
  user:
    exec:
      apiVersion: client.authentication.k8s.io/v1
      command: own-login
      env:
      - {name: PATH, value: /own}
- name: plain
  user: {token: abc}
";

    fn path_of(kubeconfig: &Kubeconfig, user: &str) -> Option<String> {
        let named = kubeconfig.auth_infos.iter().find(|named| named.name == user)?;
        let env = named.auth_info.as_ref()?.exec.as_ref()?.env.as_ref()?;
        env.iter().find(|variable| variable.get("name").is_some_and(|name| name == "PATH"))?.get("value").cloned()
    }

    #[test]
    fn a_login_command_gets_the_path_unless_it_sets_its_own() {
        let mut kubeconfig = Kubeconfig::from_yaml(CONFIG).unwrap();
        lend_path(&mut kubeconfig, std::ffi::OsStr::new("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(path_of(&kubeconfig, "cloud").as_deref(), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(path_of(&kubeconfig, "own").as_deref(), Some("/own"));
        assert_eq!(path_of(&kubeconfig, "plain"), None);
    }

    #[test]
    fn a_login_command_that_is_not_found_is_named_with_where_it_was_looked_for() {
        let kubeconfig = Kubeconfig::from_yaml(CONFIG).unwrap();
        let login = login_command(&kubeconfig, "work");
        assert_eq!(login_command(&kubeconfig, "home"), None);
        let missing = || std::io::Error::from(std::io::ErrorKind::NotFound);
        let err = kube::Error::Auth(kube::client::AuthError::AuthExecStart(missing()));
        let said = login_error(&err, login.as_ref(), Some(std::ffi::OsStr::new("/usr/bin:/bin"))).unwrap().to_string();
        assert_eq!(
            said,
            "the login command \"cloud-login\" that the kubeconfig names for this cluster could not be started: \
             it was not found in /usr/bin:/bin. Install it with the cloud SDK"
        );
        // Any other error is not about the login command.
        let other = kube::Error::Auth(kube::client::AuthError::MissingCommand);
        assert_eq!(login_error(&other, login.as_ref(), None), None);
    }

    /// The path a login command is given is the one it is looked for
    /// in: this is what makes lending it enough.
    #[cfg(unix)]
    #[test]
    fn a_command_is_looked_for_in_the_path_it_is_given() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("plancia-test-login");
        std::fs::write(&tool, "#!/bin/sh\necho found\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = std::process::Command::new("plancia-test-login").env("PATH", dir.path()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "found\n");
    }
}
