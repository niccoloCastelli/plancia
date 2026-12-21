//! The files of a container and the node shell against a real cluster.
//!
//! **Reading** runs when `PLANCIA_FILES_CONTEXT` names a context and
//! `PLANCIA_FILES_POD` a container as `namespace/pod/container`: it lists
//! `/` and `/etc`, reads `/etc/hostname` and copies it and (where the
//! image has `tar`) `/etc/ssl` or what `PLANCIA_FILES_DIR` names to a
//! temporary folder of this computer. Nothing in the cluster changes.
//!
//! **Writing** runs only with `PLANCIA_FILES_WRITE=1` as well: it copies
//! files into `/tmp` of that container and opens a shell on the node of
//! the pod, which makes a privileged pod. Point it at a throwaway
//! cluster (k3s in a container, kind, minikube), never at one that is
//! in use.

use std::time::Duration;

use plancia_core::files::{self, Detail, EntryKind, FilesError, Moved, Place};
use plancia_core::node_shell;
use plancia_core::{Catalog, ClusterSession, ConnectOptions, Gate, ObjKey, SessionError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn place() -> Option<(ClusterSession, Place)> {
    let context = std::env::var("PLANCIA_FILES_CONTEXT").ok()?;
    let pod = std::env::var("PLANCIA_FILES_POD").expect("PLANCIA_FILES_POD=namespace/pod/container");
    let mut parts = pod.split('/');
    let (namespace, name, container) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
    let session =
        ClusterSession::connect(&Catalog::load(), &context, ConnectOptions::default()).await.expect("connect");
    Some((session, Place { pod: ObjKey::new(Some(namespace), name), container: container.to_string() }))
}

fn writes() -> bool {
    std::env::var("PLANCIA_FILES_WRITE").is_ok_and(|value| value == "1")
}

#[tokio::test]
async fn live_a_container_is_listed_read_and_copied_from() {
    let Some((session, place)) = place().await else { return };
    // Reading is let through on a read-only cluster.
    let gate = Gate::default();
    gate.set_read_only(true);
    let session = session.behind(gate);

    let root = match session.list_dir(&place, "/").await {
        Ok(root) => root,
        Err(FilesError::NoTools) => {
            println!("{place} has neither ls nor a shell: nothing more to read");
            return;
        }
        Err(other) => panic!("{other}"),
    };
    println!("/ has {} entries ({:?}); remark: {:?}", root.entries.len(), root.detail, root.remark);
    let etc = root.entries.iter().find(|entry| entry.name == "etc").expect("/etc");
    assert_eq!(etc.kind, EntryKind::Directory);
    if root.detail == Detail::Full {
        assert!(etc.mode.starts_with('d') && etc.mode.len() == 10, "{}", etc.mode);
        assert!(matches!(etc.modified, files::Modified::At(at) if at > 1_000_000_000), "{:?}", etc.modified);
    }
    let folder = |entry: &files::Entry| entry.opens_as() == EntryKind::Directory;
    assert!(root.entries.windows(2).all(|pair| folder(&pair[0]) >= folder(&pair[1])), "directories first");
    for link in root.entries.iter().filter(|entry| entry.kind == EntryKind::Link) {
        println!("link {} -> {:?} leads to {:?}", link.name, link.target, link.leads_to);
    }

    let listing = session.list_dir(&place, "/etc/../etc/").await.expect("/etc");
    assert_eq!(listing.path, "/etc");
    let hostname = listing.entries.iter().find(|entry| entry.name == "hostname").expect("/etc/hostname");
    for entry in listing.entries.iter().take(8) {
        println!(
            "{:<10} {:>9} {:?} {} {:?}",
            entry.mode,
            entry.size.unwrap_or(0),
            entry.modified,
            entry.name,
            entry.target
        );
    }

    // What is not there, and what is not a directory, say so.
    assert_eq!(session.list_dir(&place, "/no/such/dir").await, Err(FilesError::NotFound("/no/such/dir".into())));
    let not_dir = session.list_dir(&place, "/etc/hostname").await;
    assert!(
        matches!(not_dir, Err(FilesError::NotADirectory(_) | FilesError::NotFound(_))),
        "a file is no directory: {not_dir:?}"
    );

    // A small text file: read, then copied.
    let preview = session.read_text(&place, "/etc/hostname", 64 * 1024).await.expect("read /etc/hostname");
    assert!(!preview.cut && !preview.text.trim().is_empty(), "{preview:?}");
    let cut = session.read_text(&place, "/etc/hostname", 3).await.expect("read 3 bytes");
    assert!(cut.cut && cut.text.len() == 3, "{cut:?}");
    assert!(session.read_text(&place, "/no/such/file", 1024).await.is_err());

    let to = tempfile::tempdir().unwrap();
    let file = to.path().join("fetched-hostname");
    let mut heard = Vec::new();
    let done = session.download(&place, "/etc/hostname", false, &file, &mut |moved| heard.push(moved)).await;
    let done = done.expect("download /etc/hostname");
    assert_eq!(done.moved.files, 1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), preview.text);
    if let Some(size) = hostname.size {
        assert_eq!(done.moved.bytes, size);
    }
    assert_eq!(heard.last().map(|moved| moved.bytes), Some(done.moved.bytes));
    assert!(session.download(&place, "/no/such/file", false, &to.path().join("x"), &mut |_| {}).await.is_err());

    // A directory, with what it holds.
    let dir = std::env::var("PLANCIA_FILES_DIR").unwrap_or_else(|_| "/etc/ssl".to_string());
    match session.download(&place, &dir, true, to.path(), &mut |_| {}).await {
        Ok(done) => {
            let name = files::split(&dir).unwrap().1;
            println!("{dir}: {} files, {} bytes, left out: {:?}", done.moved.files, done.moved.bytes, done.left_out);
            assert!(to.path().join(name).is_dir());
        }
        Err(FilesError::NoTar) => println!("{place} has no tar: directories cannot be copied"),
        Err(FilesError::NotFound(_)) => println!("{dir} is not in {place}"),
        Err(other) => panic!("{other}"),
    }

    // Writing is refused before anything is sent.
    let refused = session.upload(&place, "/tmp", std::slice::from_ref(&file), &mut |_| {}).await.unwrap_err();
    assert!(matches!(refused, FilesError::Session(SessionError::ReadOnly { .. })), "{refused}");
    let options = node_shell::Options::default();
    let pod = node_shell::pod_key("any-node", &options);
    let refused = session.start_node_shell("any-node", &pod, &options).await.unwrap_err();
    assert!(matches!(refused, SessionError::ReadOnly { .. }), "{refused}");
}

#[tokio::test]
async fn live_files_are_copied_into_a_container_and_back() {
    let Some((session, place)) = place().await else { return };
    if !writes() {
        return;
    }
    let from = tempfile::tempdir().unwrap();
    let folder = from.path().join("plancia-upload");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("a.txt"), b"first\n").unwrap();
    // Large enough to pass in many pieces.
    let big: Vec<u8> = (0..3_000_017u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    std::fs::write(folder.join("sub/big.bin"), &big).unwrap();
    let single = from.path().join("plancia single.txt");
    std::fs::write(&single, b"one file\n").unwrap();

    let mut last = Moved::default();
    let moved = session.upload(&place, "/tmp", &[folder.clone(), single.clone()], &mut |moved| last = moved).await;
    let moved = moved.expect("upload");
    assert_eq!(moved, Moved { files: 3, bytes: 6 + 3_000_017 + 9 });
    assert_eq!(last, moved);

    let listing = session.list_dir(&place, "/tmp/plancia-upload/sub").await.expect("the uploaded folder");
    let entry = listing.entries.iter().find(|entry| entry.name == "big.bin").expect("big.bin");
    if listing.detail == Detail::Full {
        assert_eq!(entry.size, Some(3_000_017));
    }
    assert_eq!(session.read_text(&place, "/tmp/plancia single.txt", 1024).await.unwrap().text, "one file\n");

    // Back again: the folder whole, and the large file alone.
    let to = tempfile::tempdir().unwrap();
    let done = session.download(&place, "/tmp/plancia-upload", true, to.path(), &mut |_| {}).await.expect("download");
    assert_eq!(done.moved, Moved { files: 2, bytes: 6 + 3_000_017 });
    assert_eq!(std::fs::read(to.path().join("plancia-upload/sub/big.bin")).unwrap(), big);
    let alone = to.path().join("alone.bin");
    session.download(&place, "/tmp/plancia-upload/sub/big.bin", false, &alone, &mut |_| {}).await.expect("download");
    assert_eq!(std::fs::read(&alone).unwrap(), big);

    // Into a directory that is not there: said, not hung on.
    let nowhere = session.upload(&place, "/no/such/dir", std::slice::from_ref(&single), &mut |_| {}).await;
    assert!(nowhere.is_err(), "{nowhere:?}");
    println!("upload into a missing directory: {}", nowhere.unwrap_err());

    // A transfer that is dropped half way leaves the session usable.
    let dropped = tokio::time::timeout(
        Duration::from_millis(30),
        session.download(&place, "/tmp/plancia-upload", true, to.path(), &mut |_| {}),
    )
    .await;
    println!("a download cut after 30 ms: {}", if dropped.is_err() { "cut" } else { "had finished" });
    assert!(session.list_dir(&place, "/tmp").await.is_ok());
}

#[tokio::test]
async fn live_a_node_shell_opens_and_cleans_up() {
    use k8s_openapi::api::core::v1::Pod;
    use kube::api::Api;
    let Some((session, place)) = place().await else { return };
    if !writes() {
        return;
    }
    let pods: Api<Pod> = Api::namespaced(session.client().clone(), place.pod.namespace.as_deref().unwrap());
    let node = pods.get(&place.pod.name).await.unwrap().spec.unwrap().node_name.expect("the pod's node");
    let options = match std::env::var("PLANCIA_NODE_SHELL_IMAGE") {
        Ok(image) => node_shell::Options::from_settings(&image, ""),
        Err(_) => node_shell::Options::default(),
    };

    let pod = node_shell::pod_key(&node, &options);
    session.start_node_shell(&node, &pod, &options).await.expect("the pod of the node shell");
    println!("node shell pod {pod} on {node}");
    let mut shell = session.node_shell(&pod).await.expect("a shell on the node");
    shell.resize(120, 30).await;
    // On the node: its host name is the node's, and process 1 is the
    // node's init, not the pod's sleep.
    shell.stdin.write_all(b"echo host=$(hostname) pid1=$(cat /proc/1/comm) uid=$(id -u); exit\n").await.unwrap();
    let mut output = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), shell.stdout.read_to_end(&mut output)).await;
    let output = String::from_utf8_lossy(&output).into_owned();
    println!("{output}");
    assert!(output.contains("uid=0"), "{output}");
    assert!(output.contains("pid1=") && !output.contains("pid1=sleep"), "{output}");
    let _ = shell.wait().await;

    // The pod goes when the shell is done with.
    session.remove_node_shell(&pod).await.expect("delete the pod");
    session.remove_node_shell(&pod).await.expect("deleting it again is no failure");
    let shells: Api<Pod> = Api::namespaced(session.client().clone(), &options.namespace);
    let mut gone = false;
    for _ in 0..60 {
        if shells.get_opt(&pod.name).await.unwrap().is_none() {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(gone, "the pod of the node shell is still there");

    // An image that cannot be pulled: said, and nothing left behind.
    let bad = node_shell::Options::from_settings("registry.invalid/none:0", &options.namespace);
    let failed = session.start_node_shell(&node, &node_shell::pod_key(&node, &bad), &bad).await.unwrap_err();
    println!("{failed}");
    let left = shells.list(&kube::api::ListParams::default().labels("plancia.dev/node-shell=true")).await.unwrap();
    assert!(left.items.iter().all(|pod| pod.metadata.deletion_timestamp.is_some()), "a pod was left behind");
    assert_eq!(session.sweep_node_shells(&options.namespace).await.unwrap(), 0);
}
