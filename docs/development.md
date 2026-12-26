# Building and developing Plancia

How to build Plancia from source, run it without a window, package it and
work on it. How to use it is in the [user guide](guide.md).

## Build and run

You need Rust 1.95 or newer (stable). On Linux, iced uses Vulkan (or OpenGL)
and Wayland or X11 at run time; the packages CI installs on Ubuntu are listed
in `.github/workflows/ci.yml`.

```bash
cargo run --release
```

```bash
cargo run --release -- --context my-context
```

Kubeconfig files come from `KUBECONFIG` (several files separated by `:`) or
`~/.kube/config`. They are merged the way `kubectl` does it: the first file to
define a context wins. Exec plugins and OIDC logins are honoured.

### Settings

Plancia keeps its settings in `$XDG_CONFIG_HOME/plancia/settings.toml`
(`~/.config/plancia/settings.toml` when that variable is not set): the theme,
the kubeconfig files you added, your favourites, the names you gave to
clusters, the ones you hid, the order of the cluster bar, the namespaces
chosen for each cluster and the column layout of each kind. An added kubeconfig is
remembered by its path only; credentials stay in the kubeconfig file. Added
files are read after `KUBECONFIG` or `~/.kube/config`, so those still win
when two files define a context of the same name, and the catalog says which
contexts were hidden that way.

```toml
theme = "system"        # or "light", "dark"
close-to-tray = true    # false: closing the window quits
title-bar = "auto"      # "system" gives the window back its desktop title bar
kubeconfigs = ["/home/me/clusters/lab.yaml"]

[[favourites]]
kubeconfig = "/home/me/clusters/lab.yaml"
context = "lab"

[[clusters]]            # a name and a short name given in the app
kubeconfig = "/home/me/clusters/lab.yaml"
context = "lab"
name = "Laboratory"
short = "LB"

[[hidden]]              # a cluster of ~/.kube/config that is not shown
kubeconfig = "/home/me/.kube/config"
context = "old-test"

[[namespaces]]          # the namespaces chosen for a cluster
kubeconfig = "/home/me/clusters/lab.yaml"
context = "lab"
chosen = ["shop", "payments"]

[columns.pods]          # the columns of a kind, for every cluster
hidden = ["IP"]

[columns.pods.widths]
Node = 140
```

### Without a window

`--check` lists the contexts, connects to one (the current context unless
`--context` names another), prints the server version and the namespaces, and
exits. With `--kinds` it also lists every kind the cluster serves, and with
`--get KIND` the objects of one kind, through the same engine the window
uses; `--watch SECONDS` then prints their changes. It only reads.

```bash
cargo run --release -- --check
```

```bash
cargo run --release -- --check --list
```

```bash
cargo run --release -- --check --context my-context --get pods --namespace default --watch 10
```

`--attach` opens a shell in a container in the terminal it is run in; the
Shell tab of the app is this, inside a terminal widget. `--node-shell NODE
--context NAME` does the same for a root shell on a node, through a
privileged pod it makes and deletes again.

```bash
cargo run --release -- --attach my-pod --container main --context my-context --namespace default
```

## Packages

```bash
packaging/linux/package.sh
```

builds `target/dist/plancia-<version>-<arch>-linux.tar.gz`, and the `.deb`
and `.rpm` when `cargo-deb` and `cargo-generate-rpm` are installed.
`packaging/macos/package.sh` builds the disk image on a Mac. The Release
workflow runs both for a tag `v<version>` and puts the packages on a draft
release.

```bash
scripts/budget.sh
```

checks the performance targets of the specification (window visible, first
list, memory) against 5,000 pods of the fake cluster; CI runs it on every
push.

## Workspace

| Crate | Depends on | Holds |
|---|---|---|
| `plancia-core` | kube, k8s-openapi | Kubeconfig loading, cluster catalog, sessions, API discovery, the resource store, list views and the relation graph as data. No GUI code |
| `plancia-ui` | iced | Theme and reusable widgets, among them the virtualised resource table and the detail panel. No Kubernetes types |
| `plancia-helm` | plancia-core | Helm releases decoded from their Secrets, revision diffs, calls to the `helm` CLI |
| `plancia-argocd` | plancia-core | Argo CD Applications read from their custom resources, and the patches that sync, refresh and roll them back |
| `plancia-automation` | plancia-core | Automations: the file format, parameters, the folders they are kept in, the four ways they run, the record of the runs |
| `plancia` | all of the above | The application; the only place core and UI meet |

## Development

```bash
cargo fmt --all --check
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

The tests need no cluster: kubeconfigs are synthetic fixtures, the connected
path runs against a small fake API server on a local port (discovery, get,
list and watch of a few kinds, one of them custom), and the UI tests use
iced's headless simulator. The UI tests also write pictures of each screen
to `target/snapshots/`. Set `ICED_TEST_BACKEND=tiny-skia` to run them without
a GPU.

The write operations, logs, exec and port-forwards also have tests against
a real cluster, which run only when `PLANCIA_LIVE_CONTEXT` names a context
of a throwaway cluster (they change it); the top of
`crates/plancia-core/tests/live.rs` says what the cluster needs.

The same fake server runs on its own, filled with pods, for trying the app
without a cluster or with a very long list. It prints the kubeconfig to use:

```bash
cargo run --release -p plancia-core --example fake_cluster -- --pods 5000 --churn 50
```

### Project rules

- **Icons come from the design system.** If something needs an icon that is
  missing, it is designed and added to the design system first, and only
  then used. Do not draw an icon ad hoc or pull one in from elsewhere. Every
  icon goes through the one `Icon` lookup in `crates/plancia-ui/src/icon.rs`,
  with its file under `assets/icons/`, so a new or redrawn icon never
  touches a call site. Until an icon exists, use a text label or a plain
  shape. `docs/icons.md` has the mapping, what is still to add and the gaps.
- **Look and feel lives in `plancia-ui`.** Colours, sizes, radii and fonts
  come from its theme tokens and style functions; no screen names a colour
  or a size of its own.
- **`plancia-core` has no GUI code and `plancia-ui` has no Kubernetes
  types.** They meet only in the `plancia` crate.

Develop widgets without a cluster in the gallery:

```bash
cargo run -p plancia-ui --example gallery
```

`PLANCIA_TRACE=1` prints startup timings (first frame, connected, namespaces
loaded, API discovered, list live) to stderr. Building with
`--features screenshot` adds scripted checks on a real display, described at
the top of `crates/plancia/src/devtools.rs`: open a list, filter, sort and
select in it, scroll it while timing the frames, and save a picture of the
window.
