//! The logins Helm is given: those of chart repositories and of OCI
//! registries that Plancia keeps in the keyring.
//!
//! Helm has no way to be told a password that is both safe and lasting:
//! `--password` shows in the list of processes, and `helm repo add` and
//! `helm registry login` write it to Helm's own files as it is. So
//! Plancia keeps the logins itself and lends them to each command it
//! runs: it writes a copy of Helm's repository list, and of its registry
//! credentials, with the logins added, into a folder only the user can
//! enter (under `XDG_RUNTIME_DIR`, which is memory, where there is one),
//! points that one `helm` process at the copies with
//! `HELM_REPOSITORY_CONFIG` and `HELM_REGISTRY_CONFIG`, and removes the
//! folder when the command ends. Helm's own files never hold them, the
//! arguments never do, and what Helm prints goes through [`Access::scrub`]
//! before anything shows it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use plancia_core::{HelmKind, HelmLogin, Logins};
use serde_json::{Value, json};

/// What stands where a password was, in what Helm printed.
pub const HIDDEN: &str = "(hidden)";

/// The logins lent to the `helm` commands Plancia runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Access {
    pub repositories: Vec<HelmLogin>,
    pub registries: Vec<HelmLogin>,
}

impl Access {
    pub fn of(logins: &Logins) -> Self {
        Self {
            repositories: logins.helm(HelmKind::Repository).clone(),
            registries: logins.helm(HelmKind::Registry).clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.repositories.is_empty() && self.registries.is_empty()
    }

    /// Whether a repository of this name has a login here.
    pub fn knows_repository(&self, name: &str) -> bool {
        self.repositories.iter().any(|login| login.name == name)
    }

    /// `text` without any password of these logins in it, as typed or
    /// as it travels (base64 of `user:password`).
    pub fn scrub(&self, text: &str) -> String {
        let mut clean = text.to_string();
        for login in self.repositories.iter().chain(&self.registries) {
            let password = login.password.expose();
            if password.is_empty() {
                continue;
            }
            clean = clean.replace(&basic(login), HIDDEN);
            clean = clean.replace(password, HIDDEN);
        }
        clean
    }
}

fn basic(login: &HelmLogin) -> String {
    base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", login.username, login.password.expose()))
}

/// Helm's repository list with the logins of `access` on the
/// repositories they are for, as JSON (which Helm reads as YAML).
/// `listed` is the text of Helm's own file; `None` where it has none.
pub fn repositories_with(listed: Option<&str>, access: &Access) -> Result<String, String> {
    let mut list = read_repositories(listed)?;
    for entry in entries_mut(&mut list) {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default();
        if let Some(login) = access.repositories.iter().find(|login| login.name == name) {
            entry["username"] = json!(login.username);
            entry["password"] = json!(login.password.expose());
        }
    }
    Ok(list.to_string())
}

/// Helm's repository list as Helm wrote it after a command, without the
/// user name and password of the repositories `named`: what goes back
/// into Helm's own file.
pub fn repositories_without(listed: &str, named: &[&str]) -> Result<String, String> {
    let mut list = read_repositories(Some(listed))?;
    for entry in entries_mut(&mut list) {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        if named.contains(&name.as_str()) {
            entry["username"] = json!("");
            entry["password"] = json!("");
        }
    }
    serde_saphyr::to_string(&list).map_err(|_| "Helm's repository list could not be written".to_string())
}

fn read_repositories(listed: Option<&str>) -> Result<Value, String> {
    let empty = || json!({"apiVersion": "", "generated": "0001-01-01T00:00:00Z", "repositories": []});
    let Some(listed) = listed.filter(|text| !text.trim().is_empty()) else { return Ok(empty()) };
    // The reason may quote a line with a password of the user's own.
    let list: Value =
        serde_saphyr::from_str(listed).map_err(|_| "Helm's repository list could not be read".to_string())?;
    Ok(if list.is_object() { list } else { empty() })
}

fn entries_mut(list: &mut Value) -> impl Iterator<Item = &mut Value> {
    list.get_mut("repositories").and_then(Value::as_array_mut).into_iter().flatten().filter(|entry| entry.is_object())
}

/// Helm's registry credentials (the file `helm registry login` writes,
/// in Docker's format) with the logins of `access` added, as JSON.
pub fn registries_with(kept: Option<&str>, access: &Access) -> Result<String, String> {
    let mut config: Value = match kept.filter(|text| !text.trim().is_empty()) {
        Some(text) => {
            serde_json::from_str(text).map_err(|_| "Helm's registry credentials could not be read".to_string())?
        }
        None => json!({}),
    };
    if !config.is_object() {
        config = json!({});
    }
    if !config.get("auths").is_some_and(Value::is_object) {
        config["auths"] = json!({});
    }
    for login in &access.registries {
        config["auths"][login.name.as_str()] = json!({ "auth": basic(login) });
    }
    Ok(config.to_string())
}

/// The copies a `helm` process is pointed at, in a folder of their own
/// that goes when this does.
#[derive(Debug, Default)]
pub struct Lent {
    folder: Option<PathBuf>,
    /// The variables the process is started with.
    pub env: Vec<(&'static str, PathBuf)>,
    /// Helm's own repository list, and the copy of it.
    pub repositories: Option<(PathBuf, PathBuf)>,
}

impl Drop for Lent {
    fn drop(&mut self) {
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// Where Helm keeps its repository list and its registry credentials,
/// from what `helm env` printed.
pub fn places(env: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    let of = |name: &str| {
        let line = env.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='))?;
        Some(PathBuf::from(line.trim().trim_matches('"'))).filter(|path| !path.as_os_str().is_empty())
    };
    (of("HELM_REPOSITORY_CONFIG"), of("HELM_REGISTRY_CONFIG"))
}

impl Access {
    /// Write the copies for one command. `env` is what `helm env`
    /// printed; `always` makes the copy of the repository list even
    /// without a login for it (for `helm repo add`, which writes to it).
    pub fn lend(&self, env: &str, always: bool) -> Result<Lent, String> {
        let (repositories, registries) = places(env);
        let mut lent = Lent::default();
        let wants_repositories = always || !self.repositories.is_empty();
        if !wants_repositories && self.registries.is_empty() {
            return Ok(lent);
        }
        let folder = private_folder()?;
        lent.folder = Some(folder.clone());
        let read = |path: &Path| match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("{} could not be read: {err}", path.display())),
        };
        if let (true, Some(own)) = (wants_repositories, repositories) {
            let copy = folder.join("repositories.yaml");
            private_file(&copy, &repositories_with(read(&own)?.as_deref(), self)?)?;
            lent.env.push(("HELM_REPOSITORY_CONFIG", copy.clone()));
            lent.repositories = Some((own, copy));
        }
        if let (false, Some(own)) = (self.registries.is_empty(), registries) {
            let copy = folder.join("registry.json");
            private_file(&copy, &registries_with(read(&own)?.as_deref(), self)?)?;
            lent.env.push(("HELM_REGISTRY_CONFIG", copy));
        }
        Ok(lent)
    }
}

/// A new folder only the user can enter: in the session's runtime
/// folder, which is memory and goes at logout, or among the temporary
/// files where there is none.
fn private_folder() -> Result<PathBuf, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let name = format!("plancia-helm-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let folder = base.join(name);
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder).map_err(|err| format!("{} could not be made: {err}", folder.display()))?;
    Ok(folder)
}

/// Write a new file only the user can read.
pub(crate) fn private_file(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(path).and_then(|mut file| file.write_all(text.as_bytes()));
    written.map_err(|err| format!("{} could not be written: {err}", path.display()))
}

/// Put Helm's repository list back after `helm repo add` wrote to the
/// copy: as Helm left it, without the logins of the repositories
/// `named`. Written beside the file and renamed over it.
pub(crate) fn give_back(lent: &Lent, named: &[&str]) -> Result<(), String> {
    let Some((own, copy)) = &lent.repositories else { return Ok(()) };
    let written = std::fs::read_to_string(copy).map_err(|err| format!("Helm's repository list was not kept: {err}"))?;
    let clean = repositories_without(&written, named)?;
    let folder = own.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder).map_err(|err| format!("{} could not be made: {err}", folder.display()))?;
    let beside = folder.join(format!(".repositories.yaml.plancia-{}", std::process::id()));
    let _ = std::fs::remove_file(&beside);
    private_file(&beside, &clean)?;
    std::fs::rename(&beside, own).map_err(|err| {
        let _ = std::fs::remove_file(&beside);
        format!("{} could not be written: {err}", own.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use plancia_core::prometheus::Secret;

    fn login(name: &str, password: &str) -> HelmLogin {
        HelmLogin { name: name.into(), username: "ada".into(), password: Secret::new(password) }
    }

    const LISTED: &str = "apiVersion: \"\"\ngenerated: \"2026-12-01T10:00:00Z\"\nrepositories:\n- caFile: \"\"\n  name: open\n  password: \"\"\n  url: https://charts.example.com\n  username: \"\"\n- name: private\n  url: https://private.example.com\n  username: \"\"\n  password: \"\"\n- name: theirs\n  url: https://theirs.example.com\n  username: bob\n  password: their-own\n";

    #[test]
    fn a_repository_list_takes_the_logins_and_gives_them_back() {
        let access = Access { repositories: vec![login("private", "pw-1"), login("gone", "pw-2")], registries: vec![] };
        let with: Value = serde_json::from_str(&repositories_with(Some(LISTED), &access).unwrap()).unwrap();
        let entries = with["repositories"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!((entries[0]["username"].as_str(), entries[0]["password"].as_str()), (Some(""), Some("")));
        assert_eq!((entries[1]["username"].as_str(), entries[1]["password"].as_str()), (Some("ada"), Some("pw-1")));
        // A login the user gave Helm themself stays as it is.
        assert_eq!(entries[2]["password"].as_str(), Some("their-own"));
        assert_eq!(with["generated"].as_str(), Some("2026-12-01T10:00:00Z"));

        let back = repositories_without(&with.to_string(), &["private"]).unwrap();
        assert!(!back.contains("pw-1") && back.contains("their-own") && back.contains("https://private.example.com"));
        let again: Value = serde_saphyr::from_str(&back).unwrap();
        assert_eq!(again["repositories"][1]["username"].as_str(), Some(""));
        assert_eq!(again["repositories"][0]["caFile"].as_str(), Some(""));

        // No file yet: an empty list Helm can add to.
        let fresh: Value = serde_json::from_str(&repositories_with(None, &access).unwrap()).unwrap();
        assert_eq!(fresh["repositories"].as_array().map(Vec::len), Some(0));
        // A file that is not one is refused without quoting it.
        let refused = repositories_with(Some("repositories: [\npassword: their-own"), &access).unwrap_err();
        assert!(!refused.contains("their-own"));
    }

    #[test]
    fn registry_credentials_take_the_logins_beside_the_users_own() {
        let access = Access { repositories: vec![], registries: vec![login("ghcr.io", "pw-1")] };
        let kept = r#"{"auths":{"docker.io":{"auth":"Ym9iOnRoZWlycw=="}},"credsStore":"desktop"}"#;
        let with: Value = serde_json::from_str(&registries_with(Some(kept), &access).unwrap()).unwrap();
        assert_eq!(with["auths"]["ghcr.io"]["auth"].as_str(), Some("YWRhOnB3LTE="));
        assert_eq!(with["auths"]["docker.io"]["auth"].as_str(), Some("Ym9iOnRoZWlycw=="));
        assert_eq!(with["credsStore"].as_str(), Some("desktop"));
        let fresh: Value = serde_json::from_str(&registries_with(None, &access).unwrap()).unwrap();
        assert_eq!(fresh["auths"]["ghcr.io"]["auth"].as_str(), Some("YWRhOnB3LTE="));
    }

    #[test]
    fn what_helm_prints_is_scrubbed_of_passwords() {
        let access =
            Access { repositories: vec![login("private", "pw-1")], registries: vec![login("ghcr.io", "pw-2")] };
        let printed = "GET https://ada:pw-1@private.example.com Authorization: Basic YWRhOnB3LTE= and pw-2";
        let clean = access.scrub(printed);
        assert_eq!(clean, "GET https://ada:(hidden)@private.example.com Authorization: Basic (hidden) and (hidden)");
        assert_eq!(Access::default().scrub(printed), printed);
    }

    #[test]
    fn the_copies_are_private_and_go_with_the_command() {
        let dir = std::env::temp_dir().join(format!("plancia-helm-lend-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let own = dir.join("repositories.yaml");
        std::fs::write(&own, LISTED).unwrap();
        let env = format!(
            "HELM_BIN=\"helm\"\nHELM_REGISTRY_CONFIG=\"{}\"\nHELM_REPOSITORY_CONFIG=\"{}\"\n",
            dir.join("registry/config.json").display(),
            own.display()
        );
        // No login: nothing is written, and Helm reads its own files.
        let none = Access::default().lend(&env, false).unwrap();
        assert!(none.env.is_empty() && none.folder.is_none());

        let access =
            Access { repositories: vec![login("private", "pw-1")], registries: vec![login("ghcr.io", "pw-2")] };
        let lent = access.lend(&env, false).unwrap();
        let names: Vec<_> = lent.env.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["HELM_REPOSITORY_CONFIG", "HELM_REGISTRY_CONFIG"]);
        let folder = lent.folder.clone().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
            for (_, copy) in &lent.env {
                assert_eq!(std::fs::metadata(copy).unwrap().permissions().mode() & 0o777, 0o600);
            }
        }
        assert!(std::fs::read_to_string(&lent.env[0].1).unwrap().contains("pw-1"));
        assert!(std::fs::read_to_string(&lent.env[1].1).unwrap().contains("YWRhOnB3LTI="));
        // Helm's own file is as it was.
        assert_eq!(std::fs::read_to_string(&own).unwrap(), LISTED);

        // Given back after a command that wrote to the copy: no login.
        give_back(&lent, &["private"]).unwrap();
        let back = std::fs::read_to_string(&own).unwrap();
        assert!(!back.contains("pw-1") && back.contains("their-own") && back.contains("private"));
        drop(lent);
        assert!(!folder.exists());
        let _ = std::fs::remove_file(&own);
        let _ = std::fs::remove_dir(&dir);
    }
}
