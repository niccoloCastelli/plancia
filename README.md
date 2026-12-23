# Plancia

A lightweight, fast-loading native Kubernetes desktop UI, inspired by
OpenLens. One native binary built with Rust, [kube](https://kube.rs) and
[iced](https://iced.rs); no Electron, no webview.

*Plancia* is Italian for a ship's bridge, and for a dashboard. Kubernetes is
Greek for helmsman, so this is where the helmsman steers from.

The full specification and roadmap are in [docs/spec.md](docs/spec.md).

## Status

Version **1.3.2**. Every milestone of the [specification](docs/spec.md)
is done, from M0, Foundation, to M9, the 1.0 release, and the versions
since have added to it. How to use Plancia is in
the [user guide](docs/guide.md); what each version brought is in the
[changelog](CHANGELOG.md).

## Install

Packages for Linux (`.deb`, `.rpm`, and an archive with an installer) and a
disk image for macOS are on the
[releases page](https://github.com/niccoloCastelli/plancia/releases); the
[user guide](docs/guide.md#installing) says how to install each. Or build
it: see [Build and run](#build-and-run).

## What it does

- The app lists the contexts of your kubeconfig, connects to the ones you
  open, and shows each cluster's version and namespaces. Every cluster has
  a tile in the cluster bar at the far left; hovering shows its name and
  state, and a right click opens its menu: connect or disconnect, star it,
  move it up or down, rename it, open its settings, or remove it.
- The window has its own title bar with the File, View and Help menus.
  File > Import kubeconfig adds another kubeconfig file; Settings holds the
  theme and the list of added files; Help > About shows the version,
  licence and source link.
- A cluster can be starred as a favourite. Favourites come first in the
  cluster bar and on the Clusters page.
- A cluster can be given a name and a two-letter short name of its own, and
  hidden from view. None of this touches a kubeconfig file: **Hide** takes
  one cluster out of the cluster bar and the Clusters page, whatever file
  it comes from, and Settings shows hidden clusters again. A file you
  added is forgotten in Settings.
- **Remove from kubeconfig...** is the one thing that edits a kubeconfig
  file: it takes a cluster's context out of the file it comes from, with
  the cluster and user entries nothing else uses, after a question that
  lists what goes and what stays. The rest of the file is left as written.
- A right click on a cluster opens its menu wherever clusters are listed:
  its tile in the cluster bar, its row on the Clusters page, its card on
  the Fleet page.
- Every kind the cluster serves, built in or custom, can be browsed live:
  the sidebar sections (Nodes, Workloads, Config, Network, Storage,
  Namespaces, Access Control, Custom Resources) list their kinds, and the
  chosen one shows as a table that follows the cluster through a watch.
- One namespace choice per cluster, at the foot of the sidebar, limits every
  namespaced list to any number of namespaces; its checklist can be searched
  and opens with Ctrl+Shift+N. Lists also have a text filter. Custom
  resources show the printer columns their definition declares.
- Tables sort, select one or several rows (Ctrl, Shift, Ctrl+A, the arrow
  keys), and have a context menu that copies names and a read-only kubectl
  command. Columns can be resized by their header's edge, fitted with a
  double click, and shown or hidden; this is remembered per kind. The
  other tables (Helm, Argo CD, Traffic paths and so on) resize the same
  way. While the pointer is on a table its rows do not move: new rows wait
  behind an "N new" line and deleted ones stay dimmed until the pointer
  leaves.
- A list as you arranged it (the namespaces chosen, the filter, and the
  columns with their order, widths and sort) can be kept under a name as
  a saved view, from the Views button in its header, and applied in one
  step from there, from the Views group of the left menu or from the
  command palette. A view belongs to its cluster or, with In every
  cluster, to all of them. Pin keeps one object at hand in the Pinned
  group of the left menu, with its namespace and how it stands; one that
  was deleted stays, marked missing.
- Any row expands in place into its related resources, and those expand
  again: a Deployment into its ReplicaSet, its pods and their containers; a
  CronJob into its Jobs and their pods; a Service or a Node into its pods; a
  pod into the ConfigMaps, Secrets, claims, service account and node it
  uses, and each of those back into the pods that use it. Right and Left
  open and close a row from the keyboard. Closed, a row says how the pods
  under it stand ("1 CrashLoopBackOff", "3/4"), and carries an OOM badge
  when one of them was OOM-killed.
- Enter, or a press on a row, opens a read-only side panel that can be
  dragged wider: properties, labels, annotations, conditions and the YAML,
  which scrolls sideways and folds by block (Ctrl+Shift+[ and ] at the
  caret). Values and YAML can be selected and copied. A Secret's values are
  hidden until asked for.
- Tab and F6 move the keyboard between the cluster bar, the left menu, the
  table and the side panel; Escape closes the panel, then clears the
  selection.
- Only what is on screen is watched: a list, the pods it rolls up, and
  what an open row leads to. A watch stops 30 seconds after its
  list was left, and changes reach the window in batches, at most one
  every 100 ms.

- The row menu changes the cluster: delete, scale, restart, pause and
  resume, suspend, trigger a CronJob, cordon and drain. What removes or
  moves things asks first, with the objects by name.
- The YAML of an object can be edited in the side panel: Validate lets the
  server check it without storing anything, Apply replaces the object.
  The editor indents by itself (Enter, Tab, Shift+Tab), undoes and redoes,
  marks the line where the text stops being YAML, and knows the fields of
  the kind from the cluster's own OpenAPI documents, custom resources
  included: it lists the fields that fit while a key is typed (Ctrl+Space
  anywhere), the values a field names after its colon, and warns of
  fields the kind does not have. Blocks fold while editing, Ctrl+F finds
  and Ctrl+H replaces, Ctrl+S applies, and when the server refuses the
  text the fields it names are marked on their lines. Automations and Helm
  values are written in the same editor.
- ConfigMaps and Secrets list their data; a Secret's values show only when
  asked. Events has its own section, and the side panel lists the events
  about its object.
- Create resource (Cluster menu, the + of a list's header, the command
  palette, Ctrl+N) opens as a tab of the dock under the page, so the
  cluster stays in reach while you write: an editor on a starter
  template for each common kind, on a template of your own, or on a
  `.yaml`, `.yml` or `.json` file dropped on the window. Validate asks
  the server to check every document and stores nothing; Apply creates
  each object, or changes an existing one to what the text says, custom
  kinds too, and says how each document went.
- A Secret's values in the side panel are hidden until asked for, copied
  decoded and edited as text; keys can be added, renamed and removed.
  Only what changed is sent, and a Secret that changed in the cluster
  meanwhile is not overwritten.
- Whatever has containers has a Logs tab (follow, search, previous run,
  one container or every pod of a workload); a pod has a Shell tab with a
  terminal in a container, and its ports can be forwarded to this machine.
- Files, in the menu and the side panel of a pod, lists a directory of a
  container in a tab of the dock and copies files and whole directories
  to this computer and back, the way `kubectl cp` does: by running `ls`
  and `tar` in the container, with nothing installed there. Shell on
  node starts a small privileged pod on the node and enters the node
  through it; Plancia asks before it does, and deletes the pod when the
  shell ends.

- The Overview of a cluster says whether it is healthy, how full it is and
  what is wrong: the API server's readiness checks, nodes, pods and
  workloads; CPU, memory and pods against what can be allocated, with
  requests, limits and (from metrics-server) usage, per cluster and per
  node; a list of problems with OOM kills first; and the pods, workloads
  and namespaces that use the most.

- Helm lists the releases of the cluster, read from Helm's own Secrets, so
  it needs no `helm` command: chart and versions, history, the values you
  supplied and the ones the chart computes with, the manifest, the notes,
  what the release installed, and the difference between two revisions.
  Install, upgrade, roll back and uninstall run the `helm` command when
  it is installed. A chart is installed, and a release upgraded, from a
  page in three steps: the chart (of a repository, an `oci://` registry,
  a folder, an archive or a URL), your values beside the chart's own, and
  a preview of what Helm would make of it, rendered without touching the
  cluster. A command is followed while it runs, with what Helm says, the
  objects of the release as they are in the cluster, and what holds it
  back in plain words. Logins for private repositories and registries are
  kept in the system keyring and lent to each `helm` command.

- Argo CD lists the Applications of the cluster with their sync and health,
  grouped by project or ApplicationSet, read from Argo CD's custom
  resources with cluster access alone. An Application shows its source
  and destination, its resources, its last operation and its history, and
  can be synced (all or some resources, pruning, dry run), refreshed,
  stopped and rolled back. Its Diff tab shows what a sync would change,
  resource by resource: the comparison Argo CD itself makes, asked of
  Argo CD's API server through the cluster with a login kept in the
  system keyring.

- Traffic paths, under Network, shows how traffic reaches your pods:
  every Ingress and every Gateway API route of the namespaces you chose
  opens into the Services it sends to, with host, path and port, and
  each Service into the pods behind it. What is broken is said on its
  line: a Service that does not exist, a port the Service does not have,
  a Service with no endpoints or with none ready, a selector that
  matches no pods, a route to another namespace that no ReferenceGrant
  allows. The view only reads.

- Access, under Access Control, shows what a service account, a user, a
  group or you may do in the cluster, worked out from its roles and
  bindings: by scope and resource, with the verbs, the role and binding
  that grant each, and marks on dangerous grants. "Can it...?" asks the
  API server one question and shows Allowed or Denied with the reason.
  It only reads and asks, so it works on a read-only cluster too.

- Automations are saved commands that run on a resource, or on the
  cluster: on this computer with the cluster and namespace set, in a
  container of a Pod, in a temporary Pod that is removed afterwards, or in
  a debug container added to a Pod. Each is a YAML file with typed
  parameters whose defaults come from the resource, kept for every
  cluster or for one, and copied between clusters with one action. They
  are in the menu of the rows they apply to; a run is a terminal, and
  every run is recorded with its values, its exit code and what it wrote.
  With several rows selected an automation runs on each, four at a time
  (a setting), each with its own output and state and one summary for
  all, and can be run again on the same resources. A temporary Pod can be
  given a service account, environment variables (also from a Secret or a
  ConfigMap), a node, resources and volumes; a debug container the
  environment. The folder is
  `~/.config/plancia/automations/`, so it can be kept in Git; the format
  is in [docs/automations.md](docs/automations.md).

- Where a cluster runs Prometheus, the cluster page and the side panel of a
  Node, a Pod or a workload show the last 24 hours of CPU and memory, or
  the last hour, 6 hours or 7 days, with the range of each chart on its axes.
  Plancia finds Prometheus among the Services and asks it through the API
  server, so it needs no port-forward; the settings of a cluster can name
  an address or a Service instead, or turn it off. A Prometheus at an
  address that wants a login gets a password or a token, kept in
  the system keyring (in `logins.toml` beside the settings, readable by
  you alone, where there is no keyring). Without
  Prometheus the
  page shows the readings of metrics-server it collected while open.

- Ctrl+K opens the command palette: type part of a name to go to a view,
  a cluster or a namespace, to run a command of the menus or an action on
  the selected rows, to run an automation, or to open a resource of the
  list on screen.
- On Linux, closing the window keeps Plancia running with an icon in the
  system tray, where the desktop has one: clusters stay connected, and
  logs, shells, port-forwards and automations go on. A press on the icon
  shows the window again; its menu has Show Plancia and Quit. On macOS the
  icon is in the menu bar, and the Dock icon shows the window again too.
  Settings, Window turns this off.

Plancia changes a cluster only when you ask it to, through one of the
actions above, or by running an automation you wrote; browsing only gets,
lists and watches. Measurements taken at M1 are in
[docs/spec.md](docs/spec.md#measurements).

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

## Licence

GPL-3.0-only; see [LICENSE](LICENSE). The bundled fonts and icons keep their
own licences, listed in [assets/README.md](assets/README.md).
