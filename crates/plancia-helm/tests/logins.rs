//! A chart repository that wants a login, and the real `helm` command:
//! the login Plancia keeps reaches Helm for each command, and stays out
//! of Helm's own files, of the arguments and of what is printed. Runs
//! where `helm` is installed; it needs no cluster, and Helm's files are
//! in a folder of the test's own.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use plancia_core::HelmLogin;
use plancia_core::prometheus::Secret;
use plancia_helm::cli::{self, Access, Action, Options, Target};

const PASSWORD: &str = "s3cret-Pa55 w0rd";
/// `ada:s3cret-Pa55 w0rd`, as HTTP basic authentication sends it.
const BASIC: &str = "YWRhOnMzY3JldC1QYTU1IHcwcmQ=";

/// The requests a repository got: the path, and whether it was let in.
type Seen = Arc<Mutex<Vec<(String, bool)>>>;

/// A chart repository of one chart that answers 401 to whoever does not
/// send the login. It notes every request: its path and whether it was
/// let in.
fn repository(archive: Vec<u8>) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (notes, base) = (seen.clone(), address.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or_default().to_string();
            let wanted = format!("authorization: basic {}", BASIC.to_lowercase());
            let allowed = head.lines().any(|line| line.to_lowercase() == wanted);
            notes.lock().unwrap().push((path.clone(), allowed));
            let index = format!(
                "apiVersion: v1\nentries:\n  demo:\n  - apiVersion: v2\n    name: demo\n    version: 0.1.0\n    \
                 appVersion: \"1.0\"\n    description: A chart behind a login\n    urls:\n    - {base}/demo-0.1.0.tgz\n\
                 generated: \"2026-12-01T10:00:00Z\"\n"
            );
            let (status, body): (&str, Vec<u8>) = match (allowed, path.as_str()) {
                (false, _) => ("401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"charts\"", b"no".to_vec()),
                (true, "/index.yaml") => ("200 OK", index.into_bytes()),
                (true, "/demo-0.1.0.tgz") => ("200 OK", archive.clone()),
                (true, _) => ("404 Not Found", b"nothing".to_vec()),
            };
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (address, seen)
}

/// Every file under `folder`, read as text.
fn texts(folder: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else { return found };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(texts(&path));
        } else {
            found.push((path.display().to_string(), String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into()));
        }
    }
    found
}

#[tokio::test]
async fn a_repository_login_is_lent_to_helm_and_never_left_behind() {
    let Some(helm) = cli::find() else {
        eprintln!("skipped: helm is not installed");
        return;
    };
    let scratch = std::env::temp_dir().join(format!("plancia-helm-logins-{}", std::process::id()));
    let home = scratch.join("helm");
    let runtime = scratch.join("runtime");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&runtime).unwrap();
    // Helm's files, and the folder the copies go to, are the test's own.
    // SAFETY: this test is the only one of its binary, and nothing else
    // reads the environment while it is set.
    unsafe {
        std::env::set_var("HELM_REPOSITORY_CONFIG", home.join("repositories.yaml"));
        std::env::set_var("HELM_REPOSITORY_CACHE", home.join("cache"));
        std::env::set_var("HELM_REGISTRY_CONFIG", home.join("registry/config.json"));
        std::env::set_var("XDG_RUNTIME_DIR", &runtime);
    }

    // A chart of one ConfigMap, packaged.
    let chart = scratch.join("demo");
    std::fs::create_dir_all(chart.join("templates")).unwrap();
    std::fs::write(chart.join("Chart.yaml"), "apiVersion: v2\nname: demo\nversion: 0.1.0\nappVersion: \"1.0\"\n")
        .unwrap();
    std::fs::write(chart.join("values.yaml"), "mode: slow\n").unwrap();
    let config = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {{ .Release.Name }}\ndata:\n  mode: {{ .Values.mode | quote }}\n";
    std::fs::write(chart.join("templates/config.yaml"), config).unwrap();
    let packed = Command::new(&helm).arg("package").arg(&chart).arg("--destination").arg(&scratch).output().unwrap();
    assert!(packed.status.success(), "{}", String::from_utf8_lossy(&packed.stderr));
    let (address, seen) = repository(std::fs::read(scratch.join("demo-0.1.0.tgz")).unwrap());

    let login = HelmLogin { name: "private".into(), username: "ada".into(), password: Secret::new(PASSWORD) };
    let access = Access { repositories: vec![login.clone()], registries: Vec::new() };
    let nobody = Access::default();

    // Without the login the repository cannot be added, and Helm's
    // answer does not need scrubbing to be shown.
    let refused = cli::add_repo(&helm, "private", &address, None).await.unwrap_err();
    assert!(refused.contains("401"), "{refused}");
    // With it, it is: Helm lists it, and its own file has no login.
    let added = cli::add_repo(&helm, "private", &address, Some(&login)).await.expect("the repository is added");
    assert!(added.contains("private"), "{added}");
    let listed = cli::repos(&helm).await.unwrap();
    assert_eq!(listed, vec![cli::Repo { name: "private".into(), url: address.clone() }]);

    // Every later command is lent the login for as long as it runs.
    assert!(cli::update_repos(&helm, &nobody).await.is_err(), "no login, no update");
    cli::update_repos(&helm, &access).await.expect("an update with the login");
    assert_eq!(cli::versions(&helm, "private/demo").await.unwrap(), ["0.1.0"]);
    let cache = home.join("cache/demo-0.1.0.tgz");
    assert!(cli::show_values(&helm, "private/demo", "", &nobody).await.is_err(), "no login, no chart");
    let values = cli::show_values(&helm, "private/demo", "", &access).await.expect("the chart's values");
    assert_eq!(values.trim(), "mode: slow");
    // An install renders it without a cluster.
    let _ = std::fs::remove_file(&cache);
    let own = scratch.join("values.yaml");
    std::fs::write(&own, "mode: fast\n").unwrap();
    let action = Action::Install {
        chart: "private/demo".into(),
        version: "0.1.0".into(),
        values: own,
        options: Options::default(),
    };
    let target = Target {
        name: "demo".into(),
        namespace: "default".into(),
        kubeconfig: scratch.join("no-kubeconfig"),
        context: "none".into(),
    };
    let release = cli::preview(&helm, &action, &target, &access).await.expect("a preview");
    assert!(release.manifest.contains("mode: \"fast\""), "{}", release.manifest);
    // The command that is shown and run has no login among its arguments.
    let shown = format!("{} {:?}", cli::command_line(&action, &target), cli::arguments(&action, &target));
    assert!(!shown.contains(PASSWORD) && !shown.contains("ada") && !shown.contains("password"), "{shown}");

    // The repository saw the login on the requests that were let in.
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().any(|(path, allowed)| path == "/index.yaml" && *allowed));
    assert!(seen.iter().any(|(path, allowed)| path == "/demo-0.1.0.tgz" && *allowed));

    // Nothing Helm keeps holds the password, as typed or as it is sent,
    // and the copies are gone.
    for (path, text) in texts(&home) {
        assert!(!text.contains(PASSWORD) && !text.contains(BASIC), "{path} holds the login");
    }
    let own_list = std::fs::read_to_string(home.join("repositories.yaml")).unwrap();
    assert!(own_list.contains("name: private") && own_list.contains(&address), "{own_list}");
    assert_eq!(texts(&runtime), Vec::new(), "the copies are removed when the command ends");
    assert_eq!(std::fs::read_dir(&runtime).unwrap().count(), 0);

    // Removed, Helm forgets the repository.
    cli::remove_repo(&helm, "private").await.unwrap();
    assert_eq!(cli::repos(&helm).await.unwrap(), Vec::new());
    std::fs::remove_dir_all(&scratch).unwrap();
}
