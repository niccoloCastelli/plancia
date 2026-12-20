//! A kubeconfig for a local command: a copy of the file a context comes
//! from, with that context as the current one and the namespace of the
//! resource as its namespace, so that `kubectl`, `helm`, `stern` or a
//! script act on what was selected without being told.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The fields of a kubeconfig that name a file, which may be relative to
/// the kubeconfig's folder.
const FILES: [&str; 4] = ["certificate-authority", "client-certificate", "client-key", "tokenFile"];

/// The kubeconfig at `source` as YAML, with `context` current and, when
/// one is given, `namespace` as its namespace. Paths in it are made
/// absolute, since the copy lives elsewhere.
pub fn kubeconfig_for(source: &Path, context: &str, namespace: Option<&str>) -> Result<String, String> {
    let text = std::fs::read_to_string(source).map_err(|err| format!("cannot read {}: {err}", source.display()))?;
    let mut config: Value =
        serde_saphyr::from_str(&text).map_err(|err| format!("cannot read {}: {err}", source.display()))?;
    let found = config["contexts"]
        .as_array_mut()
        .and_then(|contexts| contexts.iter_mut().find(|entry| entry["name"] == context))
        .ok_or_else(|| format!("{} has no context named {context}", source.display()))?;
    if let (Some(namespace), Some(fields)) = (namespace, found["context"].as_object_mut()) {
        fields.insert("namespace".to_string(), Value::String(namespace.to_string()));
    }
    config["current-context"] = Value::String(context.to_string());
    let dir = source.parent().unwrap_or(Path::new("."));
    for (list, inner) in [("clusters", "cluster"), ("users", "user")] {
        for entry in config[list].as_array_mut().into_iter().flatten() {
            let Some(fields) = entry[inner].as_object_mut() else { continue };
            for name in FILES {
                if let Some(Value::String(file)) = fields.get_mut(name)
                    && Path::new(file.as_str()).is_relative()
                {
                    *file = dir.join(file.as_str()).to_string_lossy().into_owned();
                }
            }
        }
    }
    serde_saphyr::to_string(&config).map_err(|err| err.to_string())
}

/// A kubeconfig written for one run, removed when this is dropped.
#[derive(Debug)]
pub struct TempKubeconfig {
    pub path: PathBuf,
}

impl TempKubeconfig {
    /// Write the kubeconfig for a run where only this user can read it.
    pub fn write(source: &Path, context: &str, namespace: Option<&str>) -> Result<Self, String> {
        let text = kubeconfig_for(source, context, namespace)?;
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = dir.join(format!("plancia-kubeconfig-{}-{nanos}", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).map_err(|err| format!("cannot write {}: {err}", path.display()))?;
        std::io::Write::write_all(&mut file, text.as_bytes())
            .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for TempKubeconfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
apiVersion: v1
kind: Config
current-context: prod
clusters:
  - name: lab
    cluster: { server: "https://lab:6443", certificate-authority: ca.crt }
  - name: prod
    cluster: { server: "https://prod:6443", certificate-authority: /etc/prod/ca.crt }
users:
  - name: me
    user: { client-certificate: certs/me.crt, client-key: certs/me.key }
contexts:
  - name: lab
    context: { cluster: lab, user: me }
  - name: prod
    context: { cluster: prod, user: me, namespace: live }
"#;

    #[test]
    fn the_copy_points_at_the_selected_cluster_and_namespace() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("config");
        std::fs::write(&source, CONFIG).unwrap();
        let text = kubeconfig_for(&source, "lab", Some("shop")).unwrap();
        let config: Value = serde_saphyr::from_str(&text).unwrap();
        assert_eq!(config["current-context"], "lab");
        assert_eq!(config["contexts"][0]["context"]["namespace"], "shop");
        assert_eq!(config["contexts"][1]["context"]["namespace"], "live", "other contexts are left alone");
        // Relative paths still lead to the same files; absolute ones stay.
        let ca = dir.path().join("ca.crt").to_string_lossy().into_owned();
        assert_eq!(config["clusters"][0]["cluster"]["certificate-authority"], ca.as_str());
        assert_eq!(config["clusters"][1]["cluster"]["certificate-authority"], "/etc/prod/ca.crt");
        let key = dir.path().join("certs/me.key").to_string_lossy().into_owned();
        assert_eq!(config["users"][0]["user"]["client-key"], key.as_str());

        // Without a namespace the context keeps what it had.
        let text = kubeconfig_for(&source, "prod", None).unwrap();
        let config: Value = serde_saphyr::from_str(&text).unwrap();
        assert_eq!(config["contexts"][1]["context"]["namespace"], "live");
        assert!(kubeconfig_for(&source, "nowhere", None).unwrap_err().contains("no context named nowhere"));
    }

    #[test]
    fn the_file_is_private_and_goes_with_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("config");
        std::fs::write(&source, CONFIG).unwrap();
        let temp = TempKubeconfig::write(&source, "lab", None).unwrap();
        let path = temp.path.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        drop(temp);
        assert!(!path.exists());
    }
}
