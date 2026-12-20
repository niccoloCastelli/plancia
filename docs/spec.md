# Kubernetes UI: name, spec and roadmap

Dec 19, 2026 · @Niccolo

## Name

The project name is **Plancia**, with the project at `/home/nicco/rust/plancia` and the binary called `plancia`. Plancia is the Italian word for a ship’s bridge and also for a dashboard. Kubernetes is Greek for helmsman, so the name says what the app is: the place the helmsman steers from.

All candidates below except the last two were free on crates.io on 19 December 2026. GitHub was not checked, because no GitHub account is linked to this project yet. A web search found no Kubernetes tool called Plancia.

| Name | Meaning | For | Against | crates.io |
| --- | --- | --- | --- | --- |
| **Plancia** | Ship’s bridge, dashboard | Short, easy to type, fits both the nautical theme and the product | Not self-explanatory outside Italian | Free |
| Nocchiero | Helmsman, a literal Italian translation of Kubernetes | Strong meaning | Long to type, hard to spell for non-Italians | Free |
| Lente | Lens | Clear nod to OpenLens | Reads as a Lens clone, close to an existing brand | Free |
| Coffa | Crow’s nest | Five letters, lookout metaphor | Obscure word | Free |
| Vedetta | Lookout | Fits the monitoring side | Suggests monitoring only | Free |
| Sestante | Sextant | Navigation instrument | Longer, less direct | Free |
| Timone | Rudder, helm | Good metaphor | Confusing next to Helm, taken on crates.io | Taken |
| Loupe | Small magnifying lens | Light, lens theme | Taken by a Rust profiling tool | Taken |

Plancia was approved on 19 December 2026. The other rows record the alternatives considered.

## Project goals

The project delivers a native desktop Kubernetes client that covers the daily workflow of OpenLens, starts in well under a second, and stays light on memory. The targets below are proposals to measure against from the first milestone.

| Goal | Target for 1.0 |
| --- | --- |
| Fast to load | Window visible in under 300 ms; first resource list from a reachable cluster in under 1.5 s |
| Lightweight | One native binary, no Electron or webview; under 150 MB RAM with one cluster open and idle |
| Feature rich | Browse, inspect, edit, delete, scale, restart, logs, exec and port-forward for every built-in kind and every CRD |
| Hierarchical everywhere | Any resource row expands into its related resources, to any depth, from one shared relation graph |
| Reusable UI | Every screen is assembled from one widget library; a new resource view needs configuration, not new widgets |
| Automations | Saved, parameterised CLI recipes that run against a selected resource, locally or inside the cluster |
| GitOps and packaging | Interactive Argo CD and Helm views that work with cluster access alone |
| Cluster status | One dashboard for health, capacity, consumption and current problems |

### Non-goals for 1.0

- A plugin or extension marketplace.
- A web or hosted version, accounts, or cloud sync.
- Installing or managing monitoring stacks. The app reads metrics-server and, when present, Prometheus.
- Replacing the `helm` CLI for chart rendering and installs.

## Technical stack and architecture

Plancia is a Cargo workspace in which the Kubernetes logic has no dependency on iced and the widget library has no dependency on Kubernetes. The app crate is the only place the two meet.

*Diagram: Kubernetes logic and widgets meet only in the app crate (workspace architecture · 6 crates, 3 external layers)*

Arrows point from a crate to what it depends on. The three integration crates build on `plancia-core`, and `plancia-ui` builds only on iced.

### Stack

Versions are the latest stable releases on crates.io on 19 December 2026.

| Crate | Version | Role | Notes |
| --- | --- | --- | --- |
| [kube](https://crates.io/crates/kube) | 5.3.0 | Kubernetes client, watchers, exec, port-forward | Features `client`, `config`, `runtime`, `ws`, `rustls-tls`, `oidc`, `gzip`. Needs Rust 1.95 |
| [k8s-openapi](https://crates.io/crates/k8s-openapi) | 0.29.0 | Typed Kubernetes API objects | Covers Kubernetes 1.33 to 1.37 ([kube.rs](https://kube.rs/kubernetes-version/)) |
| [iced](https://crates.io/crates/iced) | 0.14.0 | UI | Features `tokio`, `canvas`, `highlighter`, `lazy`, `advanced`, `svg`. 0.14 adds a `table` widget, reactive rendering and headless testing ([release notes](https://github.com/iced-rs/iced/releases)) |
| [iced\_term](https://crates.io/crates/iced_term) | 0.8.0 | Terminal widget for exec and automations | Built on iced 0.14 and alacritty\_terminal. To be evaluated in M3 |
| tokio | 1.x | Async runtime shared by kube and iced |  |

### Workspace crates

| Crate | Depends on | Holds |
| --- | --- | --- |
| `plancia-core` | kube, k8s-openapi | Cluster sessions, API discovery, resource store, relation graph, metrics, logs, exec, port-forward |
| `plancia-helm` | plancia-core | Release decoding, revision history, calls to the `helm` CLI |
| `plancia-argocd` | plancia-core | Typed Argo CD custom resources, sync and rollback operations |
| `plancia-automation` | plancia-core | Automation file format, parameter resolution, runners, run history |
| `plancia-ui` | iced | Reusable widgets and theme. No Kubernetes types |
| `plancia` | all of the above | The application: screens, navigation, settings, wiring |

### Design rules

1. **Everything is a dynamic resource first.** The store is keyed by cluster, group-version-kind and namespace, and holds `DynamicObject` values found through API discovery. Built-in kinds and CRDs take the same path. Typed structs are used only where a view needs specific fields.
2. **Watch only what is on screen.** A watcher starts when a view or an expanded tree row needs a kind, and stops after a grace period once nothing uses it. Lists use metadata-only watches where the columns allow it. This is the main lever for startup time and memory.
3. **Updates reach the UI in batches.** Watch events are merged in the store and delivered to iced through a subscription at most every 100 ms, so a rollout of hundreds of pods does not trigger hundreds of redraws.
4. **Relations are data, not view code.** One relation graph answers the question of which resources are related to a given one. Every hierarchical view asks the graph, so a new relation shows up everywhere at once.
5. **Views are descriptions.** A resource view is a declaration of columns, child relations, detail sections and actions. The generic table, tree and detail widgets render it.
6. **No required external binaries for reading.** Browsing, logs, exec, port-forward, Helm release inspection and Argo CD status all go through the Kubernetes API. Kubeconfig exec plugins such as cloud login helpers are honoured through kube-rs.

## Functional specification

### Clusters and navigation

- Clusters come from the default kubeconfig, `KUBECONFIG`, and any extra files or folders added in settings. Each context is one entry in a cluster catalog with a connection state.
- Several clusters can be open at once, each in its own tab with its own watchers. Closing a tab stops them.
- The sidebar follows the OpenLens grouping: Cluster, Nodes, Workloads, Config, Network, Storage, Namespaces, Events, Helm, Argo CD, Access Control, Custom Resources, Automations.
- A namespace filter and a text filter apply to every list. A command palette jumps to any kind, resource or action from the keyboard.
- **Zoom** (added after M8, for large screens). View has Zoom in, Zoom out and Reset zoom; the keys are Ctrl+= (or Ctrl++), Ctrl+- and Ctrl+0, and the wheel with Ctrl held, one step a notch, which then does not scroll. Everything in the window is drawn larger or smaller together, through the levels 75, 80, 90, 100, 110, 125, 150, 175 and 200% (`plancia_ui::zoom`): the level multiplies the window's scale factor, so widgets keep their sizes and the window keeps its size on screen. It is written to the settings file (`zoom`, in percent) at every change and the next start opens at it; a value out of range is brought within it. While typing in a shell the three keys stay the shell's, as its other Ctrl keys do: the menu and the wheel still zoom.

### Resource views

- Every kind gets a list with sortable and configurable columns, multi-select, age and status, updated live from watches.
- Selecting a row opens a detail panel with a summary, conditions, labels and annotations, related resources, events for that object, and the YAML.
- Actions on any resource: edit YAML with validation by server dry-run, apply, delete, copy name, and open related resources. Kind-specific actions: scale, restart rollout, pause and resume, trigger a CronJob, cordon and drain a node, reveal a Secret value.
- Pods add live logs (follow, search, a range of time, JSON lines read as fields, highlights, saved searches, export to a file, previous container, all containers of a workload), a shell through exec, and port-forward with a list of active forwards.
- CRDs are listed by group, and their instances use the printer columns the CRD declares.

### Hierarchical views

Any row in any list expands in place into its related resources, and those rows expand again. The relation graph in `plancia-core` supplies the children, so the same accordion works on every screen.

| Starting from | Expands to | Relation used |
| --- | --- | --- |
| Deployment | ReplicaSets, then Pods, then containers | Owner references |
| StatefulSet, DaemonSet | Pods, then containers and PersistentVolumeClaims | Owner references, volume references |
| CronJob | Jobs, then Pods | Owner references |
| Service | EndpointSlices and Pods | Label selector |
| Ingress, Gateway API routes | Services, then Pods | Backend references |
| Pod | Containers, ConfigMaps, Secrets, PersistentVolumeClaims, ServiceAccount, Node | Spec references |
| PersistentVolumeClaim | PersistentVolume, StorageClass, Pods that mount it | Binding, volume references |
| HorizontalPodAutoscaler, PodDisruptionBudget | Target workload, then its tree | Scale target, selector |
| Node | Pods on the node, in every namespace | `spec.nodeName` |
| Namespace | Workloads, then their trees | Namespace |
| RoleBinding, ClusterRoleBinding | Role and subjects | Role and subject references |
| Custom resource | Anything it owns | Owner references |
| Helm release | Resources in its manifest, then their trees | Release manifest |
| Argo CD ApplicationSet | Applications, then managed resources, then their trees | Owner references, `status.resources` |

A parent row shows a rolled-up status of its children, for example 3 of 4 pods ready with one in CrashLoopBackOff, so problems are visible before expanding.

Relations lead in circles (a ConfigMap, the pods that read it, the ConfigMap again). A line that is the same object as one it is under does not expand again, and says so, which keeps every tree finite.

### Reusable UI components

`plancia-ui` is a standalone widget crate with a gallery example for developing widgets without a cluster.

| Component | Used for |
| --- | --- |
| Resource table | Every list. Virtualised rows, sorting, column chooser, multi-select |
| Tree row and accordion | Hierarchy inside any table, with lazy loading of children |
| Detail panel | Sections, key-value grids, condition lists, label chips |
| YAML editor | View, edit and diff, with syntax highlighting |
| Log viewer | Virtualised, follow mode, search (text or expression), time range, JSON fields, highlights, saved searches, export, timestamps, wrap |
| Terminal | Exec sessions and automation output |
| Charts | Sparkline, gauge, stacked bar, time series, drawn on canvas |
| Status badge and health roll-up | One vocabulary for phase, health and sync state on every screen |
| Command palette, toasts, confirm dialog, tabs and split panes | Application chrome |

### Automations

An automation is a saved, parameterised command recipe that can be run again on any matching resource. This section reads “CLI automations to run in cluster” as covering four run modes.

| Run mode | What it does | Example |
| --- | --- | --- |
| Local | Runs a local command with the selected cluster context and namespace set | `kubectl`, `stern`, a custom script |
| Exec | Runs a command in a container of the selected Pod | Dump environment, open a database shell |
| Ephemeral pod | Starts a temporary Pod or Job from an image, streams output, cleans up | Network debugging, a one-off migration |
| Debug container | Attaches an ephemeral container to a running Pod | Tools for a distroless image |

- Automations are YAML files in `~/.config/plancia/automations/`, so they can be kept in Git and shared. That folder holds global automations, which are available in every cluster. An automation can instead be scoped to one cluster, in which case it lives in a folder for that cluster context and shows only there. The automation list marks each entry as global or per cluster, and one action copies an automation to another cluster, promotes it to global, or copies its YAML to the clipboard for pasting elsewhere. When a cluster automation has the same name as a global one, the cluster version wins.
- Parameters are typed inputs with defaults taken from the selected resource, such as its name, namespace, labels or a container name.
- An automation declares which kinds it applies to and then appears in the context menu of those resources and, once the command palette exists (M9), in the command palette.
- With several rows selected, the menu offers the automations that apply to all of them. Each resource gets a run of its own, a few at a time, with its own recorded output and state, and one summary for the whole.
- A temporary pod can be given a service account, environment variables (written in the file, or read from a Secret or a ConfigMap) and a node to run on.
- Output streams to a terminal panel. Every run is recorded with its parameters, exit code and output.
- An automation marked destructive asks for confirmation and shows the fully resolved command first.

```yaml
name: Postgres shell
appliesTo: [Pod]
matchLabels: { app.kubernetes.io/name: postgresql }
mode: exec
params:
  - name: database
    default: postgres
command: ["psql", "-U", "postgres", "{{ params.database }}"]
interactive: true
```

Every field of the file, with more examples, is in [automations.md](automations.md).

### Argo CD view

Argo CD stores Applications, ApplicationSets and AppProjects as custom resources, so the view needs only Kubernetes access to the cluster where Argo CD runs. No Argo CD token or API endpoint is needed for the first version.

- Application list with sync status, health, project, destination, target revision and last sync result, grouped by project or ApplicationSet.
- Application detail with the resource tree, per-resource sync and health, the current operation and its messages, and deployment history.
- Actions: sync with options for prune, selected resources and dry run, hard and normal refresh, terminate a running operation, rollback to a history entry. These work by patching the Application resource, the same mechanism Argo CD itself uses.
- When an Application deploys to a cluster that is also in the catalog, its resources open in that cluster’s views.
- A rendered diff of desired against live state needs the Argo CD API server. It is planned after 1.0, through a port-forward to that server.

### Helm view

Helm keeps each release revision as a Secret of type `helm.sh/release.v1`, and Helm 4 kept the same format ([migration notes](https://computingforgeeks.com/migrate-helm-3-to-helm-4-kubernetes/)). Plancia decodes those Secrets directly, so reading needs no `helm` binary.

- Release list across namespaces with chart, chart version, app version, status, revision and last update.
- Release detail with revision history, user-supplied and computed values, rendered manifest, notes, and the live resource tree.
- Diff of values and manifest between any two revisions.
- Actions: rollback, uninstall, upgrade with edited values. These call the `helm` CLI when it is installed and are disabled with an explanation when it is not.
- Installing new charts from repositories or OCI registries is planned after 1.0.

### Cluster status view

The cluster page answers three questions on one screen: is the cluster healthy, how full is it, and what is wrong right now.

- **Health**: API server readiness checks, Kubernetes version, node conditions, and counts of unhealthy workloads.
- **Capacity and consumption**: CPU and memory per cluster and per node as capacity, requests, limits and actual usage, plus pod counts against node limits. Usage comes from metrics-server.
- **History**: sparklines from samples kept in memory while the app is open. When a Prometheus endpoint is configured, history comes from Prometheus instead, over the last hour, 6 hours, 24 hours or 7 days. Prometheus support is the last feature milestone, M8, built once everything else works.
- **Problems**: a live list of warning events, pods that were OOM-killed, are crash-looping, pending or failing to pull images, and workloads below their desired replica count. Each entry opens the resource. OOM kills get their own group at the top of the list, with the container, its memory limit, last usage, restart count and time of the last kill. A container counts as OOM-killed when its last termination reason is OOMKilled, and node-level kills are picked up from OOM events. An OOM badge also shows on the pod row in every list and rolls up to its ReplicaSet, workload, node and namespace, and every pod list has an OOM-killed filter.
- **Top consumers**: namespaces, workloads and pods ranked by CPU and memory.
- The page degrades gracefully without metrics-server: capacity and requests still show, and usage is marked unavailable.

## Development steps

Development runs in ten milestones, each ending in something usable and each with one exit test. The engine and the reusable widgets come first, because Helm, Argo CD, automations and the cluster page are all built from them.

| Milestone | Scope | Done when |
| --- | --- | --- |
| M0 Foundation | Workspace and crates, CI with fmt, clippy and tests, app shell with sidebar and tabs, kubeconfig loading, cluster catalog, connection state, theme | The app opens, connects to a chosen context and shows its version and namespaces |
| M1 Resource engine | API discovery, dynamic watcher store with on-demand start and stop, batched updates, resource table, namespace and text filters, read-only detail panel and YAML | Any built-in kind or CRD can be browsed live, and a list of 5,000 pods scrolls smoothly |
| M2 Hierarchy | Relation graph, tree rows, status roll-up, view descriptions for workloads, network, storage and nodes | Deployment to ReplicaSet to Pod, CronJob to Job to Pod, Service to Pod and Node to Pod all expand in place |
| M3 Operations | YAML edit with dry-run and apply, delete, scale, restart, cordon and drain, logs, exec terminal, port-forward, events | A normal working day needs no `kubectl` for these tasks |
| M4 Cluster status | Health checks, capacity against requests, limits and usage, in-memory history, problems list, top consumers | The cluster page loads in under 2 s and matches `kubectl top` |
| M5 Helm | Release decoding, list, detail, revision diff, resource tree, rollback, uninstall and upgrade through the CLI | A release can be inspected without `helm` installed and rolled back with it |
| M6 Argo CD | Applications, ApplicationSets and projects, resource tree, sync, refresh, terminate, rollback | An out-of-sync Application can be found, synced and watched to healthy |
| M7 Automations | File format, parameters, four run modes, global and per-cluster scope with copy between clusters, context menu entries (palette entries come with the palette, in M9), run history, editor | A saved automation runs on a selected Pod with one action |
| M8 Prometheus | Prometheus endpoint per cluster in settings, auto-detection of an in-cluster Prometheus through a port-forward, history charts for cluster, node, workload and pod from Prometheus queries, fallback to in-memory samples | With Prometheus configured, the cluster page and pod details show at least 24 hours of CPU and memory history |
| M9 Release 1.0 | Settings, keyboard shortcuts, command palette with the automations in it, performance budget checks in CI, packaging for Linux and then macOS, user documentation | The performance targets hold on a real cluster and an installable package exists |

### Status

M0 to M9 are done (20 December 2026): the workspace is at version 1.0.0. Publishing the release (the tag and the packages on GitHub) is Niccolo's step.

### Decisions made in M1

- **Columns.** A kind's list is a description in `plancia-core` (`ListView`): its columns and how each cell is read from the object. About 25 built-in kinds have specific columns; custom resources use the printer columns of their CustomResourceDefinition, read once per kind when it is first opened; every other kind shows name, namespace and age. M2 extends these descriptions with child relations and detail sections.
- **Metadata-only watches.** A list whose columns only read metadata is watched as metadata only. The detail panel then reads the whole object when a row is selected, and again when that object changes.
- **First list.** Watches list with resource version 0, so the API server answers from its watch cache in one response. This is what makes a list of thousands quick; the watch that follows brings it up to date.
- **Namespace filter.** One choice per cluster, made in the picker at the foot of the left menu: all namespaces, or any number of them, from a checklist that can be searched. Every list of a namespaced kind reads it; cluster-scoped kinds ignore it. Ctrl+Shift+N opens the checklist from anywhere, and a collapsed left menu shows a small button with how many are chosen. While every namespace is watched, each row of the checklist shows how many objects of the list on screen it holds; with some namespaces chosen the others are not watched, so no numbers are shown. Up to five chosen namespaces are watched one by one, so the server filters and a user who may only read those namespaces is served; more than five use one watch of all namespaces, filtered in the app, which costs fewer connections. The choice is kept while the app runs, not yet in the settings file.
- **Reaching every kind.** Custom Resources lists the custom kinds by API group and, last, the built-in kinds no other section lists (Events, Endpoints and the like), so any kind the cluster serves can be opened.
- **Grace period.** A watch stops 30 seconds after the last list using it was left.
- **Discovery.** Aggregated discovery only (two requests), with a fallback to one request per group version that is untested, since every Kubernetes version k8s-openapi 0.29 covers has aggregated discovery.
- **Secrets.** The YAML view replaces Secret values with `(hidden)`. Revealing them is an M3 action.
- **Table.** Virtualised rows and sorting. Its behaviour after design review 1:
  - *Selection.* One or several rows: a press, Ctrl and Shift presses, Ctrl+A, Shift with the arrows. The header says how many are selected, with a button to clear. Escape closes the side panel, then clears the selection.
  - *Keyboard.* The table is a region of the focus the shell keeps, reached with Tab or F6 or by pressing a row. Up, Down, Home and End move the selection without opening the side panel (an open panel follows); Enter opens it and takes the keyboard there. The focus ring shows on the current row only after a key was used. There is no type-ahead.
  - *Columns.* Dragging the edge of a header resizes its column (48 to 900 px), a double click fits it to its content, and the button in the view header chooses which columns show; the name cannot be hidden. Widths and visibility are remembered per kind.
  - *Sideways.* Columns that share the free room have a smallest useful width (the name 160 px, a namespace 76 px, others 64 px). A table too narrow for its columns keeps their widths and scrolls sideways: the sharing columns then take a roomier width (220, 150 and 130 px), the name stays in place and the others move under its edge, header and rows together. A sideways turn of the wheel or a swipe moves it, a turn with Shift held does too, and a scrollbar shows along the bottom while the pointer is on the table. Sorting, resizing, selection, the row menu and the keyboard work the same when scrolled; moving through rows with the keyboard does not move the table sideways. When the columns fit there is no bar and they share the room as before.
  - *Live updates.* While the pointer is on the table, rows keep their place and the scroll position does not jump: a changed row updates where it is, a new row that would land in view waits behind an "N new" line under the header (pressing it lets them in), and a deleted row stays, dimmed and marked Deleted. The next sort, or the pointer leaving, puts everything in order.
  - *Context menu.* Right click, the Menu key or Shift+F10: copy the name, the namespaced name, and a read-only kubectl command with the context and namespace spelled out. A row outside the selection is selected first. Destructive entries, when M3 adds them, hover on the soft danger colour.
  - *Cells.* Text is cut with an ellipsis by an estimate of its width with the whole text in a tooltip, and numbers use the monospace face (see the iced differences below). The text of a cell cannot be selected; the context menu copies.
- **View header.** The view's name, the count as a plain number (filtered and selected counts when they apply), the text filter, the column chooser and refresh. A thin line under the table header shows a refresh in progress.
- **Loading, error and empty states.** A list that is loading shows skeleton rows, and says so in words after a few seconds. A list that cannot be loaded shows the reason on a banner with Retry, never an empty state. An empty list says which of three cases it is: nothing of this kind exists, nothing in the chosen namespaces, or nothing matches the filter, each with the action that helps (clear the filter, choose all namespaces).
- **Toasts.** Short confirmations (for example after a copy) appear at the bottom right, stack, stay while hovered and go by themselves; failures stay longer. A toast is 360 px wide whatever it says: text too long for a line goes on to the next, up to three, and the toast grows taller; the icon and the dismiss button keep to the first line. Text that needs more than three lines ends the third with an ellipsis and is whole in a tooltip on the toast.
- **Side panel.** Summary, labels, annotations, conditions and YAML. Related resources and the object's events came later (the M2 follow-ups and M3). It is a drawer over the right of the list that keeps the pointer to itself: its left edge drags between 360 px and 70 % of the page (leaving the list at least 480 px), a double click resets it, Left and Right move the edge by 16 px while the panel has the keyboard, and the width is kept while the app runs. Property values and the YAML are text that can be selected and copied; a copy button appears beside a value on hover; labels and annotations are copied whole by pressing them. With several rows selected the panel summarises the selection instead of one object.
- **YAML view.** Line numbers, keys in their own colour, sideways scrolling for long lines, and folding by indentation with a marker beside each block; a folded block shows its first line and how many lines it hides, Ctrl+Shift+[ folds and Ctrl+Shift+] unfolds the block the caret is in, and copying the YAML always copies all of it.
- **Counts in the left menu.** Counts beside a kind exist only for kinds that are being watched, in the chosen namespaces: counting the others would mean watching them.
- **Confirmation dialog.** Built as a widget for M3 and shown in the gallery only: the question, where (namespace and cluster), one sentence on what happens, the objects by name (eight, then a count). Focus starts on Cancel; Left and Right move between the buttons and Enter runs the focused one.

### Decisions made in M2

- **Relations are a table in `plancia-core`** (`relation.rs`). A relation names the kind of the children and how parent and child find each other: by a key both carry (an owner's UID, a name that is referred to, a node name, a namespace) or by a label selector. A parent and a child that both live in a namespace must share it. The table covers the rows of "Hierarchical views" above except Helm and Argo CD, which come with their milestones, and adds the way back: a ConfigMap, a Secret, a ServiceAccount and a PersistentVolumeClaim open into the pods that use them. A custom resource opens into what it owns of the kinds operators create (workloads, pods, Services, ConfigMaps, Secrets, claims).
- **Any row expands in place.** The first column of a list whose kind has relations carries a chevron; children are lines of the same table, indented one step per level, each with the icon of its kind, and expand again. A row of the list itself has no icon (see the follow-ups below). A pod opens into its containers (init containers first) and then into what it reads. A Deployment shows the ReplicaSets that have or want pods, not its history.
- **A child sits under its parent's columns.** A column of the list shows, for a child of another kind, the column of the same title in the child's own list (a pod under a Deployment fills Ready, Status and Age). When no column shows the child's status, it goes under the roll-up column, and failing that after the name.
- **Roll-up.** A kind that leads to pods through relations marked eager (workloads, CronJobs, Services, Ingresses and Gateway routes, Nodes) says how those pods stand while its rows are closed. A workload says it in its Status column: a problem of its pods replaces its own status ("1 CrashLoopBackOff"). The other kinds get a Pods column ("3/4 · 1 CrashLoopBackOff", "2 completed"). The worst problem is the most severe one, and of those the most common. A pod with an OOM-killed container carries an OOM badge, and every line above it the count ("1 OOM").
- **What is watched.** The kinds a list rolls up are watched with the list, in the namespaces chosen for the cluster (the pods a Node rolls up are those of the chosen namespaces; what shows under it is not limited, see the follow-ups below). Every other kind is watched only while a line that leads to it is open, and then in that line's namespace: up to five namespaces one by one, beyond that all of them. Closing the line lets the watch go after the usual grace period. A line whose children are not known yet says "Loading…", one that has none "Nothing related", and a kind that may not be read gives the reason.
- **Selection and keyboard.** A line under a row is selected, copied and opened in the side panel like a row; the kubectl command names its kind, and a container stands for its pod. Right opens a line or goes to its first child, Left closes it or goes to the line it is under. Under the pointer the lines of an open row keep their place like rows do: a child that goes stays dimmed, a new one waits behind the "N new" line.
- **Slim pods and ReplicaSets.** Of these two kinds the store keeps only what lists, relations and roll-ups read (`slim.rs`), and their list is read from the server one object at a time, each slimmed before the next is parsed. The side panel reads the whole object from the cluster when one is selected, as it does for lists watched as metadata only. JSON objects keep the order of their fields (`preserve_order`), which also lets a slimmed map give back the room of what was dropped.
- **Kept across restarts.** The namespaces chosen for a cluster and the column layout of each kind (widths and hidden columns; the same for every cluster) are in the settings file. A chosen namespace that no longer exists is dropped when the cluster's namespaces are known.
- **Not in M2.** A "Related" section in the side panel (the tree in the list is the only place relations show), an OOM-killed filter for pod lists and the roll-up on Namespaces (both with the cluster page, M4), and the tree widget in the gallery example. The Related section and the gallery page came with the follow-ups below.

### M2 follow-ups (20 December 2026)

- **No kind icon on the rows of a list.** A row of the list itself shows its chevron and then its name: every row is of the list's kind, so the icon said nothing and cost the name about three characters. No room is kept for it. The lines under a row keep the icon of their kind, because kinds are mixed there.
- **A node's pods are those of every namespace.** Under a Node show all the pods scheduled on it, whatever namespaces are chosen for the cluster. While the choice is narrower than all namespaces, the first line under the node says so in muted text: "All namespaces. The namespace filter does not apply here." (while they are being read, "Reading every namespace…"; when the cluster does not allow it, that only the chosen namespaces show, and the server's reason). This costs nothing until a node is opened: only then are its pods asked for, by a watch of pods in every namespace with the field selector `spec.nodeName=<node>`, so the server sends that node's pods and no others; closing the node lets the watch go after the usual grace period. A node can therefore always be opened while namespaces are chosen, even when it holds no pod of theirs. The Pods column of the node, the OOM count and the honeycomb in its side panel still count the chosen namespaces only, open or closed, so every row of the list is counted the same way. The same holds for a Node that shows under a pod. A relation says that its children are found in every namespace, and by which field (`everywhere` in `relation.rs`); the Node's is the only one. Notes are lines that take the width of the table, not of the name column. A line under a row says its namespace in muted text after its name when the list has no Namespace column, as the list of nodes does not, so each pod under a node says where it lives; the name has the room first, and a tooltip gives the namespace whole.
- **No way back into a tree.** A line that is the same object (same kind, namespace and name) as one of the lines it is under does not open: it has no chevron, the Right key does nothing on it, and the tree model refuses to open it whoever asks. After its name it says, in muted text, "back to start" when it is the row the tree started from and "already shown above" when it is another line on the way down; a tooltip gives the reason in a sentence. Its status and OOM badge are left out, since the line further up shows them. Pressing it still selects it and opens the side panel on it, like any line. The depth limit of eight levels stays as a safety net only.
- **Related, in the side panel.** The Summary tab has a Related section after the conditions. It is worked out in `plancia-core` (`related.rs`) from the same relation table as the tree:
  - *Owners*, upward and nearest first: the owner references of the object, and their owners where known (a pod's ReplicaSet and then its Deployment, its Job and then its CronJob).
  - *What the object leads to*, one group per kind, as a tree would show under it. What an object names is read off the object itself: a pod's ConfigMaps, Secrets, volume claims, service account and node; the Services of an Ingress or a route; the target of an autoscaler; the volume and storage class of a claim; the role and service accounts of a binding. What it owns or selects is looked for: the ReplicaSets with pods of a Deployment, the pods of a ReplicaSet, StatefulSet, DaemonSet, Job or Service, the Jobs of a CronJob, the pods that use a ConfigMap, a Secret, a claim or a service account, the EndpointSlices of a Service, what a custom resource owns.
  - *What leads to the object*: the Services that select a pod; the Ingresses and HTTPRoutes that send to a Service; for a Deployment, a StatefulSet or a DaemonSet the Services and disruption budgets that select the pods its template makes, and for the first two the autoscaler that targets it.
  - Each entry is a line with the icon of its kind, its name and its namespace. Pressing it opens the list of its kind filtered to that name, selects the object and opens the side panel on it. An entry is a name: the object may not exist (a pod can name a ConfigMap that was never made), and then the list it opens is empty. Groups without entries are not shown; when nothing is related the section says "Nothing related." in one line, and a kind that may not be read is named with the reason.
  - What is looked for is found among objects watched in the object's namespace for as long as the panel shows it (for a pod: ReplicaSets, Jobs and Services), through the same store as the lists, and let go after the usual grace period. Secrets and ConfigMaps are only ever watched for this as metadata (to find what a custom resource owns), and nothing of a Secret but its name is shown or read. Kinds the cluster does not serve are left out.
  - Not looked for: the pods of a Node (they are in its tree and its honeycomb) and what a Namespace or a StorageClass holds in every namespace, which would mean watching the whole cluster for one panel. An entry in a namespace outside the chosen ones opens a list that does not show it.
- **The gallery** has a Resource tree page with sample data: a closed row, open ones, lines two and three levels down, rows without an icon, both marks of a line that leads back, the note under a node, and a row with nothing related. The lines of the Related section are a widget of `plancia-ui` (`detail::links`).

### Decisions made in M3

- **Operations are data in `plancia-core`** (`ops.rs`): delete, scale, restart, pause and resume a rollout, suspend and resume, trigger a CronJob, cordon, uncordon and drain. Each says which kinds it applies to and whether it asks first. The row menu offers what applies to everything selected; an operation that turns a state around is offered in the direction the first object calls for. Delete, Restart and Drain ask in the confirmation dialog with the objects by name (focus on Cancel); Scale asks for a number. A toast says how each went, and the first failure in the server's words. Operations run one object after the other, so one failure does not stop the rest.
- **Drain** cordons the node and evicts its pods through the eviction API, so disruption budgets hold. Pods of DaemonSets, mirror pods and finished pods stay. It does not wait for the pods to be gone.
- **Editing YAML.** Edit in the YAML tab reads the latest version whole (a Secret's values included, as stored) into an editor. Validate sends it as a server dry-run; Apply replaces the object. The text keeps the resource version it was read with, so an object that changed meanwhile is refused, never overwritten. The name, namespace and kind cannot be changed. While an edit is open the panel stays on its object: Escape and other rows do not take it away, Cancel does.
- **Secrets and ConfigMaps** list their data in the summary. A Secret's values are decoded and stay hidden until Reveal values is pressed; the copy button copies a value either way.
- **Events** is a section with the cluster's events, the last one seen first, with type, reason, object, message and count. The side panel lists the events about its object, read when it opens and again when the object changes, at most every five seconds.
- **Logs** open in a tab of the dock (below) for whatever has containers, from the Logs action of the side panel or of a row's menu: one container, a pod, or every pod under a workload (up to 20 containers, each line with its pod). It starts from the last 500 lines of each and follows; leaving the end stops following and returning resumes it. Search keeps the lines that match; Previous reads the run before the last restart; Times and Wrap change how lines show (wrapped, the last 500 show); Copy takes what shows. The newest 10,000 lines are kept. The controls are one line above the log. A log is read for as long as its tab is open, also while another tab or another cluster is on screen; after a reconnect it starts over.
- **Port-forward.** The side panel of a pod lists the ports its containers declare, each with Forward: a free local port, open to this machine only, carried to the pod through the API server. Open forwards show on the pod and in a bar above every list of the cluster, with Stop; they end with the connection to the cluster. Forwarding to a Service and choosing the local port come later.
- **Shell.** The Shell action of a pod (side panel or row menu) opens a tab of the dock with a terminal (`iced_term`, on alacritty's terminal). It runs Plancia itself in a pseudo-terminal with `--attach`, which opens a shell in the container through the API server (bash where the image has it, else sh) and carries keys and output. So a shell needs no `kubectl`, and `plancia --attach POD --container NAME --context NAME` works in any terminal. Every Shell is a shell of its own, so a pod can have several. The terminal keeps its own dark colours in the light theme for now.
- **The dock** (added after M8) holds shells and logs as tabs along the bottom of the content area, right of the left menu and under the page with its side panel, as in Lens. The side panel keeps two tabs, Summary and YAML.
  - *Tabs.* A new tab comes to the front and takes the keyboard. Tabs stay while other kinds and sections are browsed; each cluster has its own, and they close with it. A tab shows the icon of its kind (terminal, scroll-text), its name and a close button. The name is the pod's, with `/container` when the tab is about one container of a pod that has several; the logs of a workload carry the workload's name. Asking for logs that a tab already reads shows that tab. Closing a shell ends it, closing a log stops reading it, and closing the last tab takes the dock away.
  - *Strip.* `widget::tab_bar` in `plancia-ui`: 36 px on `bg-subtle` with a hairline under it; the active tab takes `bg` and joins the content, in medium weight, with a 2 px accent line on its top edge; the others are `text-secondary` and fill with `chrome-hover` under the pointer. Names are cut in the middle when the strip is crowded (36 characters with one tab, down to 10), whole in a tooltip. At the right, two buttons collapse the dock to its strip (chevron-down; chevron-up expands it again) and maximise it over the page (maximize-2, window-restore); pressing a tab of a collapsed dock opens it.
  - *Size.* The top edge is a 5 px handle: dragging it resizes the dock between 120 px and what leaves the page 160 px, a double click goes back to 280 px. The height is the same for every cluster and is written to the settings file (`dock-height`) when a drag ends, on a reset and on a step of the keys; the next start opens the dock at it, within the same bounds.
  - *Keyboard.* Ctrl+W closes the tab in front, Ctrl+PageUp and Ctrl+PageDown go round the tabs. The dock is a focus region after the page's: Left and Right move between tabs, Enter gives the keyboard to the shell or to the log's search field, Delete closes, Up and Down move the edge; the ring is on the tab in front. A shell keeps the keys it takes (Ctrl+W deletes a word there, Tab completes): from a shell, Ctrl+PageUp and Ctrl+PageDown still leave the tab and Ctrl+Shift+W closes it.
  - *Selecting text in a log.* Dragging over the lines selects text, across lines and in wrapped lines too; a double click takes a word (names and paths hold together), a triple click the line, Shift and a press reach from where the selection began, Ctrl+A takes everything that shows. Ctrl+C or Ctrl+Shift+C copies it as it shows: time of day, source and text, a line break between lines. The selection is kept by line read, not by place on screen, so it stays on its text while lines arrive and moves up with it when the oldest 2,000 go; it ends when its lines are gone, or when the search or Times changes what shows. While the button is down the view does not follow the log. The view does this itself (`plancia-ui/src/log.rs`): a read-only editor over 10,000 changing lines would lay all of them out again with every burst, and loses the colours of time and source. Only the lines in view take part, so a full log draws like a short one; taking in 512 lines at the cap takes about 0.3 ms in an unoptimised build. A drag that comes within 16 px of an edge of the view, or goes past it, scrolls the log that way, sideways for long lines and up or down: one step of 200 px a second at the edge and one more for every 24 px past it, up to 1,600. It scrolls on a timer, so it goes on while the pointer is held still, and the selection keeps reaching to the text nearest the pointer; the timer ends when the button is let go. Wrapped lines scroll up and down only, and there the selection reaches again once the pointer is back over the text. Not there yet: extending with Shift and the arrow keys.
  - *Code.* Model in `crates/plancia/src/dock.rs` (one `Dock` in each `ClusterTab`), view in `dock_view.rs`, the panel with its edge, modes and buttons in `plancia-ui/src/dock.rs`.
- **Tests.** The fake API server takes writes when a test asks for it. `crates/plancia-core/tests/live.rs` runs the write operations, YAML apply, logs, exec and port-forward against a real throwaway cluster when `PLANCIA_LIVE_CONTEXT` is set; it was run against k3s 1.31 in a container.
- **Not in M3.** Watching a rollout or a drain to its end, a diff before applying YAML, forwarding to a Service, the terminal in the gallery, and the M2 leftovers (a Related section in the side panel, the tree in the gallery; both done since, see the M2 follow-ups).

### Decisions made in M4

- **The cluster page is the Overview section**, the first thing an open cluster shows. Its cards, top to bottom: Health, Capacity, Nodes, Problems, Top consumers, then the connection facts and the namespaces that were there before.
- **What it watches.** While the page shows, the nodes, pods, Deployments, StatefulSets, DaemonSets, ReplicaSets and events of the whole cluster, through the same store as the lists (a list opened afterwards starts with what is already there). The namespace choice does not limit the page: it is about the cluster. Leaving the page lets the watches go after the usual grace period.
- **Usage** comes from metrics-server (`metrics.k8s.io/v1beta1`), read every 15 seconds together with the API server's readiness checks (`/readyz?verbose`); the metrics API cannot be watched. Without metrics-server the page shows capacity and requests, says that usage is not available, and leaves the top consumers out.
- **Figures** are worked out in `plancia-core` (`status.rs`) from the objects: capacity is a node's `allocatable`; requests and limits are those of the containers of pods that have not finished; a workload is healthy when its ready pods reach what it wants. Quantities are read in `quantity.rs`.
- **Gauges** follow the design system: usage against what can be allocated, with the request and the limit marked on a scale, green below the request, amber between request and limit, red past the limit; without marks green to 80 %, amber to 95 %, then red. On a node and on the cluster the limit is marked only when the limits add up to at least the requests: otherwise they are those of the few pods that have one, and cap nothing.
- **History** is one sample of the cluster's usage per reading, an hour at most, kept while the page shows and drawn as a sparkline under the CPU and memory gauges. Prometheus replaces it in M8.
- **Problems**, in this order: OOM kills (the container, its memory limit, what it uses now, its restarts, when it was last killed), crash loops, images that cannot be pulled, pending pods, workloads below their desired replicas, and the warning events of the last hour (20 at most). A name opens the list of its kind, filtered to it. Up to eight of a kind are listed, the rest counted.
- **Top consumers**: the five pods, workloads and namespaces that use the most CPU or memory. A pod counts for the workload that owns it, through its ReplicaSet.
- **OOM-killed filter.** A list of pods has an OOM-killed button that keeps the pods with a container that was OOM-killed (it sets the text filter, which also finds them when typed).
- **The namespace choice on the cluster page** (decided by Niccolo on 20 December 2026, after M8). Problems, the OOM kills among them, and Top consumers show only what is in the namespaces chosen in the namespace selector; with all namespaces chosen they cover the cluster, as before. Health, Capacity and Nodes are always of the whole cluster, as a node has no namespace, and so are the warning events about a node or anything else without a namespace. The 20 warning events are the latest of the chosen namespaces. A card that keeps to a choice says so in its header, in the small secondary text: "in shop" for one namespace, "in 3 namespaces" for more; the cards of the whole cluster say nothing. The caption of the honeycomb, on the Pods card and in a node's side panel, is in the same small secondary text. With nothing wrong in the choice, Problems reads "Nothing is wrong in shop right now.", or "Nothing is wrong in these 3 namespaces right now." The filter is `status::in_namespaces`, applied in `Overview::refresh` to what the page already holds: a change of the choice asks the cluster for nothing.
- **Pod honeycomb** (added after M8). The Pods card of the cluster page, after Capacity, and the Pods section of a node's side panel draw every pod as a hexagon cell (`plancia-ui/src/honeycomb.rs`, cells from `status::pod_cells`), ordered by namespace and then by workload, the OOM-killed ones solid. Like Problems and Top consumers, and unlike the nodes' health and capacity, it follows the namespace choice, and its caption says so ("41 in 3 namespaces"). Resting on a cell shows its pod, namespace and state; pressing it opens the list of pods filtered to that pod, with the side panel on it. The comb is a part of the window Tab goes to: the arrow keys, Home and End move between cells and Enter opens one. Up to 400 pods a cell is 22 px tall, above that 12 px, and above 2,000 pods a cell stands for a workload (the worst of its pods; it opens the workload). A node's comb shows the pods the list of nodes holds for it, grouped by ReplicaSet for those of a Deployment.
- **Not in M4.** Per-node history, the roll-up of OOM kills on the Namespaces list, node-level OOM events as their own entries (they show among the warning events), and gauges in the side panel of a pod.

### Decisions made in M5

- **Reading is native.** `plancia-helm` decodes Helm's release Secrets (type `helm.sh/release.v1`: JSON, gzipped, in base64 twice), so the Helm section works with cluster access alone. It was checked against Secrets written by Helm 4.3.
- **Only Helm's Secrets are watched.** A store query can carry a label selector; the section watches Secrets with `owner=helm` in every namespace, so no other Secret of the cluster is ever sent. The watch runs while the section shows.
- **A release is the newest of its revisions.** The list has one row per release: name, namespace, chart, chart version, app version, status, revision, when it was deployed. The namespaces chosen for the cluster and a text filter limit it. Revisions are decoded when first looked at and kept while the section shows.
- **The side panel** has five tabs. Summary: chart, versions, revision, what Helm said, the notes, and the actions. Values: the ones the user supplied, or the ones the chart computes with (the chart's own, overridden key by key). Manifest: the rendered YAML. History: every revision the cluster keeps; one can be shown in the other tabs or compared with the one shown. Resources: the objects of the manifest as they are in the cluster right now (below), each a way to the list of its kind filtered to it.
- **Comparing** two revisions shows the differences of the supplied values and of the manifest, line by line, from the older to the newer, with three unchanged lines around each change.
- **Changing a release goes through the `helm` CLI**: roll back to a revision, uninstall, upgrade. The command names the kubeconfig file, the context and the namespace, so nothing depends on the user's shell; a rollback and an uninstall show it in the confirmation. Without `helm` on the `PATH` the actions are disabled and the page says why. What Helm prints becomes the toast.
- **Upgrade** asks for the chart as `helm upgrade` takes it (a repository chart, an `oci://` reference, a folder), a version, and the values, starting from the ones supplied. Helm does not record where a chart came from, so the chart reference is the user's to give. The values go to `helm` in a file only the user can read, deleted when the command ends.
- **Tests.** `crates/plancia-helm/tests/live.rs` installs, upgrades, reads, compares, rolls back, upgrades again and uninstalls a release of its own with the real `helm` on a throwaway cluster when `PLANCIA_LIVE_CONTEXT` is set.
- **The Resources tab is live** (added after M8). Every object of the manifest is a row of the resource table, in the manifest's order, with a status mark and word, ready of desired, and with a panel wider than 560 px the restarts of its pods, wider than 700 px the kind in words (the icon and its tooltip say it otherwise).
  - *Workloads* (Deployment, StatefulSet, DaemonSet, ReplicaSet, Job, CronJob, Pod) read Healthy with every replica ready, Progressing while some are not, Degraded with the worst problem of their pods (`Degraded · 1 CrashLoopBackOff`), Failed when nothing is ready for an error, a rollout passed its deadline or a Job failed; also Scaled to zero, Completed, Suspended, Scheduled. Pods with an OOM-killed container carry the OOM mark of every list, rolled up to whatever holds them.
  - *Other kinds*: a claim or volume its phase, a Service its type, the ready pods its selector finds, `no ready endpoints` or a load balancer's address, an Ingress its address or `No address`, anything else its Ready, Available or Established condition, or Present.
  - *Missing* is an object the manifest holds and the cluster does not (dimmed); *Kind not served* one whose kind the cluster does not know; *Cannot be read* one the user may not list.
  - *Tree.* A row opens into what the relation graph rolls up under it: a Deployment into its ReplicaSets, pods and containers, a Service into its pods. A press on any row opens the list of its kind on that object.
  - *Watches* are the store's, scoped to the release: each namespaced kind in the namespaces the release has objects in (Secrets and ConfigMaps as metadata only, so their contents are never sent), an object without a namespace by its name (a store query can name one object, sent as a field selector). Nothing is watched for the whole cluster; the watches are let go when the tab or the panel closes.
  - *Code.* The words of each kind in `plancia-helm/src/live.rs`, the model in `crates/plancia/src/helm/live.rs`, drawn with `Table` and `TreeCell` of `plancia-ui`. The restarts column is hidden in a panel of the default width.
- **Not in M5.** Hooks, a diff of computed values, watching a running command's output, keyboard focus in the release list, and installing charts (after 1.0).

### Decisions made in M6

- **Argo CD is read from its custom resources.** `plancia-argocd` reads an Application: project, source (one, or the first of several with the rest counted), the revision it follows and the one it was compared with, destination, sync and health, the resources it manages with theirs, the last operation, the history, the conditions. No Argo CD token or endpoint is used. A cluster that does not serve Applications says that Argo CD is not there.
- **The list** shows every Application of the cluster with sync, health, project, destination, revision and the time of its last sync, grouped by project (the default), by the ApplicationSet that generated it, or flat. Groups are rows of the table that open and close, drawn with the tree cell of M2. A text filter matches names, projects and states, so "outofsync" finds what needs attention.
- **The side panel** has three tabs. Summary: where it deploys from and to, whether automated sync is on, the last operation with its phase and message, the conditions. Resources: what the Application manages, each with its sync and health and the health check's message; in the cluster on screen a name opens the list of its kind on that object. History: the deployments, the latest first.
- **Actions are patches of the Application**, the way Argo CD's own API server does them, which its controller then acts on. Sync writes `operation.sync` with pruning, dry run and, when resources are ticked in the Resources tab, only those. Refresh and Hard refresh set the `argocd.argoproj.io/refresh` annotation. Stop sets the phase of the running operation to `Terminating`, after a question. Rollback syncs to a deployment of the history, with its source and without pruning, after a question; like Argo CD it is refused while automated sync is on, which would undo it.
- **Following an operation** needs nothing more: the watch brings the Application's new state, so a sync is seen through to Synced and Healthy on the list and in the panel.
- **Every action says that it goes on and how it ended** (added after M6: a patch the API server took said only "Asked for a sync" for five seconds, and nothing told whether Argo CD did anything). The section remembers what it asked for until the controller has finished it:
  - *At once*, the button that was pressed shows the spinner and takes no press, a toast with the spinner says "Syncing shop", the Sync column of the row says Syncing, Refreshing, Stopping or Rolling back in place of the sync status, and a line under the buttons of the side panel says where it has got: sending the request, waiting for Argo CD, or the phase and message of the operation. The row and that line also show an operation someone else started.
  - *A sync or a rollback* is followed on `status.operationState`: the state that was there before the patch is told from the new one by its start, end and phase; Running keeps the spinner, Succeeded ends it with a success, Failed or Error with a failure that carries Argo CD's message. *A refresh* is done when the controller has taken the `argocd.argoproj.io/refresh` annotation away again (the annotation was seen and is gone, or `status.reconciledAt` changed, or the Application was read at a later resource version than the patch left and has no annotation). *A stop* is done when the operation no longer runs; the sync it stopped then ends without a failure of its own.
  - *The outcome* is a toast, bottom right, and stays in the line under the buttons, which has room for the whole message, until the panel closes. A patch the API server refuses (or a cluster that is not connected) is a failure with the server's words.
  - *No answer*: when the controller shows no sign for 30 seconds after an operation or a stop was asked for, or 60 seconds after a refresh, the spinner stops and a failure says that no response was seen and asks whether Argo CD's application controller runs. An operation that is Running is never given up on.
  - *Away from the section* the outcome is still reported. While something that was asked for is not finished, or a toast about it is still to be read, the section and its watch are kept when the page shows something else, and its toasts lie over whatever page that is. Once nothing is followed and no toast is left, the watch is let go as before. The same holds in a cluster tab that is not the one on screen: its toasts are there when the tab shows again.
  - *Sync all and Refresh all*, above the list, ask the same of every Application the list shows: all of them, or the ones the filter lets through (a closed group counts), which the words beside the buttons say. Both ask first, naming them. Sync all offers what the sync of one does, pruning and a dry run, both off to begin with; it syncs each to the revision it follows and leaves out the ones with an operation running. Refresh all is a normal refresh; there is no hard refresh of all. Each Application is followed as if it had been asked alone (its row and its side panel say so), but one toast speaks for all: "Syncing 12 applications: 5 done", then "Synced 12 applications" or "The sync failed for 2 of 12: shop, billing". Why one failed stays in its side panel until that panel was open. The button waits, with the spinner, until all are through.
- **The spinner turns.** `loader-circle` is drawn by a widget of `plancia-ui` (`spinner.rs`) wherever the icon is asked for: lists that load, toasts of something under way, buttons that wait. It makes a turn a second. While one is on screen it asks for the next frame and draws the icon at the angle of that moment; the application's view is not rebuilt for it, and nothing is asked for once it is gone.
- **An Application that deploys to another cluster leads there when that cluster is connected.** The destination is matched against the clusters connected in tabs: by the address of the API server (ignoring case, a trailing slash and `:443`) and by name, against the kubeconfig's cluster name and context name. `https://kubernetes.default.svc` and `in-cluster` are the cluster on screen. When one matches, the Destination of the Summary is a link that shows that cluster's tab, and the names in Resources open the list of their kind on that object in that tab. When none does, the destination is plain text and the names are not links: nothing is opened or connected. ApplicationSets and AppProjects get no lists of their own; Applications are enough (they stay reachable under Custom Resources).
- **Tests.** The patches are checked in `crates/plancia-argocd/tests/live.rs` against a real API server with Argo CD's own CustomResourceDefinition (which validates them), when `PLANCIA_LIVE_CONTEXT` is set. The feedback was checked headless through the app's own message handler (the task it returns is run, so a dropped patch would fail the test), and once by hand against Argo CD's stable release on a throwaway k3s: a refresh, a hard refresh and a sync of an Application, seen from the spinner to the outcome. No sync was ever started on a cluster that is in use.
- **Not in M6.** The resource tree with parents and children beyond what the Application lists, a rendered diff (needs Argo CD's API server, after 1.0), and keyboard focus in the list.

### Decisions made in M7

- **An automation is a YAML file** read by `plancia-automation`: `name`, `description`, `appliesTo` (kinds; none means it needs no resource), `matchLabels`, `mode` (`local`, `exec`, `pod`, `debug`), `params`, `command` (a list of words, or one line that a shell runs), `interactive`, `destructive`, `image` (the temporary pod's or the debug container's), `container`, `namespace` (of a temporary pod without a resource). A file with a field it does not know, or a text that names something that does not exist, is refused with the reason when it is read, not when it runs.
- **What a text can use**: `{{ params.<name> }}`, `{{ resource.name }}`, `{{ resource.namespace }}`, `{{ resource.kind }}`, `{{ resource.container }}`, `{{ resource.labels.<key> }}` and `{{ cluster.context }}`. Parameters are a string, a `number`, a `boolean` or a `choice` of `choices`; a default may use the resource. When an exec or debug automation names no container and the pod has several, the container is asked for like a parameter.
- **Where they are kept**: `automations/` beside the settings file holds the global ones, `automations/clusters/<context>/` those of one cluster. A cluster's automation wins over a global one of the same name, and the list says so on the global one. Files are kept as written, comments included.
- **Running is in three steps**, so that what will happen can be shown first: the inputs with their defaults, the plan (the command as it will run, and where), the run. An automation that asks nothing and is not destructive runs at once: one action. Otherwise a dialog asks for the values and shows the resolved command; a destructive one always asks.
- **A run is a terminal** in the Automations section that runs Plancia itself with `--run-plan <file>`, as the Shell tab does with `--attach`. That process does what the plan says and records the run. So an automation needs no `kubectl` unless its own command calls it, and a run goes on while the user looks at something else.
  - `local`: the command runs on this computer with `KUBECONFIG` set to a private copy of the kubeconfig in which the cluster is the current context and the namespace of the resource its namespace (and `PLANCIA_CONTEXT`, `PLANCIA_NAMESPACE`). The copy is removed when the run ends.
  - `exec`: the command runs in the container through the API server.
  - `pod`: a Pod `plancia-<name>-` is created from the image with `restartPolicy: Never`, its output is followed (or a terminal attached when interactive), and it is deleted when the run ends, is stopped, or cannot start.
  - `debug`: an ephemeral container is added to the Pod, targeting the chosen container so that it sees its processes. Kubernetes keeps ephemeral containers listed in the Pod; the run says so.
- **Stopping** closes the terminal, which hangs the run up: it removes its temporary pod and records itself as stopped. A command started with exec may go on in its container, as with `kubectl exec`.
- **The history** is one JSON file for each run in `runs/` beside the settings: automation, cluster, resource, values, command, start and end, exit code or error, and the last 256 kB of what it wrote as plain text. The newest 200 are kept. An interactive local command has the terminal to itself, so only its exit code is recorded.
- **The Automations section** has the library (name, how it runs, on what, where it is available, description) and the runs. An automation opens in a side panel as YAML that is checked while it is typed, with Run (for those that need no resource), Save, Copy to (every cluster, or one cluster of the catalog), Copy YAML and Delete. New starts from a template; Paste makes one from YAML on the clipboard. Automations that apply to a resource are in the menu of its row, after the operations.
- **Tests.** The format, the folders, the history and the kubeconfig copy are unit tests; the app's part is tested against the fake API server (which runs nothing); the three ways of running in a cluster are in `crates/plancia-automation/tests/live.rs` against a real one when `PLANCIA_LIVE_CONTEXT` is set.
- **Not in M7.** The command palette does not exist yet (Ctrl+K is reserved for it), so automations are not in it. Decided by Niccolo on 20 December 2026: nothing is built for it now, and automations join the command palette when it is built in M9. A temporary pod takes no volumes.

### Decisions made after M7

Niccolo's answers of 20 December 2026 to what M7 left open. The file format is described in [automations.md](automations.md).

- **An automation runs on several resources at once.** With several rows selected in a list, the menu offers the automations that apply to every one of them, by kind and by `matchLabels`; an object selected on two lines of the tree counts once. On several resources the question is always asked, also by an automation that asks nothing on one: it names the resources (eight, then a count) and shows the command for the first.
- **Each resource gets a run of its own**: its own plan, terminal and record, so its output is recorded apart from the others'. A value left as it is offered is worked out for each resource (a default of `{{ resource.name }}`, the first container of each pod); a value the user changes is the same for all.
- **Four run at a time** unless the settings say otherwise (`batch::CONCURRENCY`); the others wait and start as runs end, in the order of the list. Each run is a process, a terminal and a connection to the cluster, and in the cluster a pod or an exec the API server carries, so a selection of hundreds must not start at once. A run that fails, and a resource the command cannot be worked out for, do not stop the others.
- **What shows.** The runs of one start are listed under one head in the Runs view, with the summary ("5 succeeded, 1 failed, 2 running") and a state for the whole: running until all are over, then failed if any failed, stopped if any was stopped, else succeeded. Under it each resource has its line with its state (waiting, running, succeeded, failed, stopped), which opens its terminal or its record. The head opens the list of the resources with Stop all, which stops the runs and gives up those that wait. A notice says the summary when all are over. The order (`plancia-automation/src/batch.rs`) starts nothing itself and has no clock, so it is tested whole. Records carry the id of their batch, so the history lists them together on another day too.
- **A temporary pod takes more than an image and a command.** Under `pod`, all optional: `serviceAccount`, `env` (a `value`, or a `valueFrom` with `secretKeyRef` or `configMapKeyRef`), `envFrom` (`secretRef` or `configMapRef`, with an optional `prefix`), `nodeName` and `nodeSelector`, named and shaped as in a Pod, and filled in like the command (`{{ resource.name }}` as the node of a Node, for example). Without `pod` the manifest is what it was. Mistakes are said when the file is read: `pod` outside `mode: pod`, an empty or repeated variable name, a variable with both a value and a source, a source or an `envFrom` entry that names none or both of its two kinds, a missing name or key. Whether the account, the Secret, the ConfigMap or the node exist is the cluster's to say; a pod that cannot start fails the run with the cluster's reason and is removed. A Secret's values never pass through Plancia.
- **Tests.** The format, the validation and the order of a batch are unit tests, and the examples of `automations.md` are parsed by one. The second test of `crates/plancia-automation/tests/live.rs` starts a temporary pod with a service account, variables of all four kinds and a node on a real cluster when `PLANCIA_LIVE_CONTEXT` is set; it was run against k3s 1.31 in a container, where an automation was also run on eight pods at once from the app.
- **How many run at a time is a setting** (Niccolo, 20 December 2026): `automation-runs` in `settings.toml`, 4 unless changed, from 1 to 16, chosen in Settings under Automations among 1, 2, 4, 8 and 16. It is the same for every cluster. A change reaches the batches that are running: with more room those that wait start at once; with less, what runs goes on and no new one starts until enough have ended.
- **The question on several resources stays** (Niccolo, same day): it is asked also for an automation that would run at once on one.
- **A temporary pod also takes resources and volumes** (same day). `pod.resources` has `requests` and `limits` as in a Pod. `pod.volumes` writes in one entry what a Pod writes in two: `mountPath`, optionally `name`, `readOnly` and `subPath`, and exactly one of `persistentVolumeClaim`, `configMap`, `secret` (a name each), `emptyDir: true` and `hostPath`. The manifest gets the volume and its mount. Amounts must be quantities, mount paths and names must not repeat; a text with `{{ }}` is checked again once it is filled in.
- **A debug container takes the environment** (same day): `pod.env` and `pod.envFrom` with `mode: debug`. The rest of `pod` is refused there with the reason: the service account, the node and the volumes are those of the pod it joins, and Kubernetes gives an ephemeral container no resources.
- **Run again works on resources** (same day). A plan and its record keep the resource whole (kind, name, namespace, labels, containers), so Run again on the head of a batch runs it on the same resources after the same question, on another day too, and on one run of a resource on that resource. A batch read from the history runs again on the resources that have a record; a record written before this has none, and its Run again is disabled. A resource that no longer exists fails its own run.
- **A kubelet that cannot read a Secret yet is waited for.** Found on the test cluster: a temporary pod that names a Secret or a ConfigMap another pod named a moment before (a run started again, the runs of a batch) can wait with `CreateContainerConfigError: failed to sync secret cache`, because the kubelet is refused until the API server knows the new pod may read it and asks again after a growing pause. It passes by itself, so a run gives that message up to 75 seconds before it fails; a Secret or a key that is not there still fails at once.
- **After the design review of these screens** (design system 1797767405-0bb4, 20 December 2026):
  - *One form layout* for the app's Settings and the settings of a cluster, in `plancia_ui::form`: a label stands above its control (13 px, secondary text, 4 px above), never at its left; help or a warning is 4 px under its control, 12 px under a segmented control; the fields of a section are 12 px apart, the sections 16 px, a section's title 8 px above what it holds. Both dialogs share the header of `chrome::dialog` (the title, a ghost close button, a rule under it) and 16 px of padding. Settings stays 620 px wide with Done and changes that apply at once; the settings of a cluster stay 480 px wide with Cancel and Save.
  - *Settings.* The number of runs at a time has the label "Runs at a time" and one sentence under it: "An automation started on several resources runs on 4 at a time; the others wait their turn." Done is the secondary button: it only closes, so it is not the one filled button of the dialog.
  - *Run again that cannot be.* For a run recorded without its resource the button is disabled, with the tooltip "Recorded before runs could be repeated. Start it from the resource's menu."; nothing else is said. That the resources no longer match the automation is known only on the press, so there the button stays and a toast says "NAME no longer runs on what it ran on then."
  - *Screens.* The test `the_runs_view_renders_in_both_themes` draws the Runs view (a batch that runs, one that is over, a recorded run, a run by itself) and the settings of a cluster into `target/snapshots/` as `shell-<theme>-runs-*.png` and `shell-<theme>-edit-cluster*.png`, with the names of a stock k3s.
- **After the second design review of the Runs view** (design system 1797768281-282e, 20 December 2026):
  - *The lines of a batch* in the list name their resource by its name alone. The head says the kind once ("6 Pods · 4 succeeded, 2 failed"; "6 resources" when the kinds differ). The namespace is left out when every resource of the batch is in the same one, and comes before the name, muted, when they differ. A name too long for its room is cut at its end, on a whole letter, with an ellipsis, and is whole in a tooltip.
  - *Only the batch on screen shows its lines*: the one selected, or the one a selected run belongs to. Every other batch is its head alone.
  - *Stopping.* Between Stop and the end of a run its state is "Stopping", with the mark of something under way, and Stop is disabled; the same for a batch after Stop all, whose summary already counts the runs as stopped. A run that records nothing within 8 seconds counts as stopped.
  - *One mark for running*: the ring of the status badge, in the list, in the header and in the lines of a batch, in place of a filled dot.
  - *The count beside the title* is of what the view lists: the automations in Library, the runs in Runs, a batch counting as one.
  - *The settings of a cluster*: Favourite is a checkbox with the word "Favourite" at its right and no label above, 12 px from its neighbours like any field. The placeholder of the Prometheus field was already in the muted text colour, like every text field's.
  - *The notice at the end of a batch* uses the words of its head: "Environment on 4 Pods: 3 succeeded, 1 failed.", and "resources" only when the kinds differ.
  - *A run without its terminal.* The line "The run was stopped. Its record follows in a moment." shows only while the run is stopping; after that, without a record, it says that nothing was recorded. A run whose terminal cannot be started fails at once with the reason, where it used to be listed as running for ever.
  - *What an older record lacks.* A run recorded before resources were kept whole still has its resource in words (`target`, "Pod shop/web-1") and where it ran (`place`, "In container main of pod shop/web-1"), which the Runs view shows. It has no `resource`: the labels and the containers the resource had, which planning the automation again needs. So the header can name the pod while Run again is disabled.
  - *Screens.* The picture of the disabled Run again with its tooltip is drawn by `the_runs_view_renders_in_both_themes`, in both themes and with either renderer (`shell-<theme>-runs-again-tip`). A screen clears the stale pictures whose names start with its own, so the screens are named so that none starts another: `runs-running`, `runs-over`, `runs-recorded`, `runs-single`, `runs-again-tip`, `edit-cluster`.
- **Not yet.** Projected and CSI volumes, tolerations and affinity for a temporary pod, mounting a pod's existing volumes in a debug container, and a number of runs at a time for one automation alone.

### Decisions made in M8

- **Prometheus is reached through the API server**, not through a port-forward as first planned: a range query goes to `/api/v1/namespaces/<namespace>/services/<name>:<port>/proxy/...`, the road `kubectl proxy` takes. Nothing listens on this computer, there is no forward to keep alive, and the access is what the kubeconfig gives (`get` on `services/proxy`). An address the user gives is asked directly instead.
- **Finding it.** When a cluster connects, its Services are listed once and the likeliest Prometheus is taken: by the label `app.kubernetes.io/name: prometheus` (or the older `app: prometheus`), or by name (`prometheus`, `prometheus-...`, `...-prometheus`), on port 9090 or a port named `http-web`, `web` or `http`, a Service with an address of its own before the operator's headless one. Operators, exporters, Alertmanager and the like are left out.
- **Saying where it is.** The settings of a cluster have a Prometheus field, kept for the cluster in `settings.toml`: empty to look for it, an address (`https://...`), a Service as `namespace/name:port`, or `off`. The dialog says what is in use, or that none was found. An address that wants a login gets one (see "After M8: a login and a choice of range").
- **What is asked.** Only `query_range`, for CPU as `sum(rate(container_cpu_usage_seconds_total{...}[5m]))` and memory as `sum(container_memory_working_set_bytes{...})`, which come from the kubelet's cAdvisor and are in every usual set-up. The matchers select the cluster (all containers), a node (by the `node` label, or `instance` where the set-up has no `node`), a pod (namespace and name), or the pods of a Deployment, StatefulSet, DaemonSet, ReplicaSet or Job (by the names the controller gives its pods). A day is read as 288 readings, one every five minutes. A Prometheus that has only just started has almost nothing at that step, so the last hour is read instead.
- **Where it shows.** On the cluster page the sparklines under the CPU and memory gauges are the last 24 hours from Prometheus, drawn to their own peak, and the card says so; they are read again every five minutes. In the side panel of a Node, a Pod or a workload a Usage section shows the day of CPU and memory with the latest value and the peak. Without Prometheus the page keeps the readings of metrics-server it collects while it shows, as in M4, and the panels have no such section.
- **Failures are said where the history would be**: Prometheus's own words when it refuses a query, that it is not where it was looked for, or that the cluster does not allow the road through the API server.
- **Tests.** The fake API server answers range queries sent to a Service, with a full day of readings, for the app's tests. `crates/plancia-core/tests/prometheus_live.rs` reads from a real Prometheus when `PLANCIA_PROMETHEUS_CONTEXT` is set (it only reads); it was run against a Prometheus on a throwaway cluster, through the API server and at an address. That Prometheus was minutes old, so a full real day has not been looked at yet.
- **Not in M8.** Charts with axes and a choice of time range, and credentials for an external address (both added after M8, see below); history for single containers and namespaces, and other stores that speak the same API under other Service names (Thanos, Mimir, VictoriaMetrics) unless their address is given.

### After M8: a login and a choice of range

- **A login for Prometheus.** The settings of a cluster have a Login choice under the Prometheus field: None (the default), Password (a user name and a password, sent as HTTP basic authentication) or Token (a bearer token). The password and the token are typed into fields that hide them.
- **A login goes only to an address.** A Prometheus given as an address (`https://...`) is asked directly, and the login is sent with every query as the `Authorization` header. A Prometheus inside the cluster is asked through the API server, and there no login is sent: on that road the `Authorization` header is the one the API server reads to know who asks, so a login for Prometheus would take the place of the kubeconfig's credentials and would not be passed on to the Service. The dialog says so when a login is chosen and Prometheus is not at an address ("Not sent now..."), and warns when the address is `http://`, as the login then travels unprotected.
- **Where the login is kept.** Not in `settings.toml`: in `logins.toml` beside it (`plancia_core::Logins`), so the settings can be shown or copied without a secret in them. The password or token is in that file as typed, not encrypted; the file is written for its owner alone (mode 0600 on Unix) and removed when the last login is. Plancia has no OS keyring dependency yet; moving the logins to the keyring is open. A password or token is never printed: it is held in a type whose debug output hides it (`prometheus::Secret`), the header is marked sensitive, and a logins file that cannot be read is reported without quoting it.
- **A login that is refused** is said where the chart would be, on the cluster page (which keeps the readings of metrics-server meanwhile) and in the side panel, with the way to put it right: the `lock` icon in the muted text colour, what happened in semibold, what to do about it in the secondary text colour, and a secondary button "Cluster settings" that opens the settings of that cluster. In the side panel they stand one under the other, centred; on the cluster page they are one row under the gauges, the button at the right. The range selector stays where it is. The sentences are "Prometheus refused the login." with "Check the login in this cluster's settings." for a 401 or 403 from an address with a login; "Prometheus asks for a login." with "Give one in this cluster's settings." without one; and, for a 401 through the API server, "Prometheus asks for a login." with the advice to give the address of Prometheus, as a login cannot be sent that way (`prometheus::LoginProblem`). Any other failure stays a plain sentence without the button.
- **Showing a secret.** The Password and Token fields have an eye button at their right: `eye` shows what was typed, `eye-off` hides it again. It is a toggle, not press-and-hold: a held press that is let go outside the button would leave the secret showing, and a toggle also works from the keyboard. The secret is hidden again when another kind of login is chosen and whenever the dialog opens. The button's tooltip names the field ("Show the password"), never its content; the value goes nowhere but the field.
- **Saving the settings of a cluster** says so in a toast, "Saved settings for" and the name the cluster goes by in the app, over whatever page shows (the shell's own toasts, `shell::State::toasts`). The charts of that cluster on screen ask Prometheus again, also when nothing was changed, so one that said the login was refused either draws or says so again. The rename dialog says nothing.
- **A choice of range.** Wherever a history from Prometheus shows (the Capacity card of the cluster page, the Usage section of a Node, a Pod or a workload) a segmented control chooses 1 h, 6 h, 24 h (the default) or 7 d. It is one choice for every chart and every cluster, kept while the app runs and not across restarts. Changing it reads what is on screen again; the old chart stays until the new one arrives. The step keeps the number of readings about the same: 15 s (240 readings), 60 s (360), 5 min (288), 30 min (336). The CPU rate is taken over five minutes, and over the half hour between readings for 7 d.
- **Light axes.** A history chart (`plancia_ui::chart::history`) is the sparkline with its smallest and largest reading named on the left (CPU in millicores below a core, as `250m`, and in cores above; memory in `Mi` or `Gi`) and the time at its start, middle and end named under it, on this computer's clock: the time of day up to twelve hours, with the day of the week up to two days, the date beyond (`13 Dec`). The labels are in the muted text colour and the monospace face. The line is drawn between its own least and most, and each reading stands where its time falls, so a history that starts late starts late on the chart. The readings of metrics-server, shown without Prometheus, keep the plain sparkline against the cluster's capacity.
- **Tests.** Unit tests cover the header of each login, the step of each range and the labels of the axes. `crates/plancia-core/tests/store.rs` runs a small HTTP server that wants a login and checks that the right one is answered, a wrong or missing one is refused with the words above, and that nothing of it is sent through the API server. The live test takes `PLANCIA_PROMETHEUS_USER` and `PLANCIA_PROMETHEUS_PASSWORD`, or `PLANCIA_PROMETHEUS_TOKEN`.

### Decisions made in M9

M9 is the release: what was still missing from the specification (the command palette), what Niccolo added to it on 20 December 2026 (the application icon everywhere, closing to the system tray), the checks of the performance targets, the packages and the user documentation ([guide.md](guide.md)). Settings and the keyboard shortcuts were already there from the milestones before.

- **The command palette** (Ctrl+K, and File, Command palette…). The widget, the matching and its keys are `plancia_ui::palette`; `crates/plancia/src/palette.rs` only gathers the rows, each from the place that already offers it, so the palette has no command of its own to keep in step:
  - the commands of the menu of the selected rows (`Browser::context_items`), then the automations that apply to those rows and those that need no resource;
  - the views: every section of the left menu and every kind under it, custom kinds with their API group;
  - the clusters of the cluster bar, by the name they go by;
  - the namespaces of the open cluster ("Show only NAME", "Show all namespaces");
  - the commands of the four menus of the title bar, each once, with their shortcuts;
  - the rows of the list on screen that pass its filter, by name: Enter selects the row and opens the side panel, and leaves the filter alone.
- **Matching.** Every word typed must be in the row (its name, what it is about, its kind); a name that starts with what was typed comes first, then a name with a word that starts with it, then the rest, each in the order above. No fuzzy matching: what is listed can be said in advance. The rows are gathered once, when the palette opens; 5,000 rows are matched in well under a frame.
- **Keys.** The palette keeps the keyboard while it is open: Up and Down go round, Page Up and Page Down move by ten, Enter runs, Escape and Ctrl+K close. It closes before its row runs, so a command that asks first (Delete, an automation with parameters) shows its usual dialog. It does not open over a dialog.
- **Automations in the palette** are the same two entries the app already had: "Run NAME" on the selected rows is the row menu's command, and one that needs no resource starts as from the library (`Event::RunOn` with no resource).
- **The application icon.** `assets/logo/plancia-app-icon-linux.svg` is the window's icon and the icon the packages install as `plancia` in the desktop's icon theme (`hicolor/scalable/apps`), beside `plancia.desktop`. A Wayland desktop takes the icon of the task switcher from that entry by the window's application id (`plancia`), so a build that was not installed has the icon on X11 only. The system tray has a drawing of its own since 1.0.2, `plancia-tray-icon.svg`, made for a panel's few pixels and given to the tray as pictures, without an icon name. The macOS icon is `plancia-app-icon-macos.svg`, drawn into `Plancia.icns` when the package is built. All three are the Notte icon Niccolo chose after 1.0.
- **Closing to the system tray** (Linux). The app runs as an iced daemon: it has one window and goes on without it. Closing the window (its button, the desktop, Alt+F4) closes only the window when the setting is on and the tray has the icon; the clusters stay connected and logs, shells, port-forwards and automations go on, while the timers that only serve the screen stop. The tray is a StatusNotifierItem over D-Bus (`ksni`, Rust only, no GTK): a press on the icon shows the window, at the size it had; its menu, drawn by the desktop, has Show Plancia and Quit. File, Quit and Ctrl+Q always quit.
  - *The setting* is `close-to-tray` in `settings.toml`, on unless turned off in Settings, under Window. Turning it off takes the icon away.
  - *A desktop without a tray* (no StatusNotifierWatcher, as GNOME without the AppIndicator extension) is told apart when the app starts: closing the window then quits, and Settings says so beside the disabled checkbox. If the tray goes away while the window is closed, the window comes back.
  - *Not done:* a second start of Plancia does not find the one in the tray and starts another; macOS has no tray icon and closing its window quits.
- **A many-core machine.** The async runtime started a worker for every core and the C library kept a pool of memory for each thread: on 32 cores that cost about 3 MB. The workers are capped at eight and the pools at two (`frugal_runtime` in `main.rs`).
- **Performance budget in CI.** `scripts/budget.sh` starts the fake API server with 5,000 pods, 50 of them changing every second, runs the release build against it and reads three figures the app prints itself: the first frame, the list of pods live, and the resident memory five seconds later. It fails when one is over its limit. The limits are the targets of the table below; CI (job `budget`) runs it under xvfb with the software renderer: the runner has no graphics card and shares its processors, so the two times get much more room there (6 s and 9 s; the first run took 2.4 s and 2.8 s) and catch only what goes badly wrong, and the memory limit is 110 MB, because without a graphics driver the app holds about 95 MB there. On the development machine the script's own limits hold: 138 ms, 475 ms and 146 to 148 MB.
- **Packages.** `packaging/linux/package.sh` builds an archive with `install.sh` (under `~/.local`, or a prefix), a `.deb` (`cargo-deb`) and an `.rpm` (`cargo-generate-rpm`); each installs the program, `plancia.desktop`, the icon, the licences and the documentation. `packaging/macos/package.sh` builds a universal `Plancia.app` (Apple silicon and Intel), signs it ad hoc and packs it into a disk image. The Release workflow builds all of them for a tag `v<version>` on the oldest Ubuntu the runners offer (for an old C library) and on macOS, and puts them on a **draft** release with the notes of that version from `CHANGELOG.md`; a person publishes it. Run by hand, the workflow only builds the packages.
- **macOS, as far as it goes.** The workspace builds on macOS in CI, the tests of the crates that talk to a cluster pass there, and the package is built there. The tests of the widgets and of the app press the keys as Linux names them, so they run on Linux only. It was never run on a Mac by hand: the menus are in the window as on Linux (the design system wants them in the system menu bar), the app is not signed with a developer identity, and there is no tray icon.
- **Tests.** The matching and the keys of the palette are unit tests of `plancia-ui`; `crates/plancia/src/tests/palette.rs` drives it in the app against the fake API server (views, namespaces, rows of the list, the commands on a selection, automations) and draws it in both themes. The tray was tried on GNOME (Ubuntu 26.04, Wayland) with the app connected to a real cluster: the item registered on the session bus, the window closed and the process stayed, a press brought the window back, and Quit in its menu ended it; the press and the menu were sent over D-Bus, as the panel sends them.

### After 1.0: the log viewer

The log of the dock gained five things. What the controls look like follows what was there: text toggles in the line above the log.

- **Where things are.** Five more toggles stand after the search field: Searches, Range, JSON, Fields, Highlights; a `download` button stands beside Copy. Searches, Range, Fields and Highlights each open a column 300 px wide at the right of the lines, one at a time, with its title, a close button and a body that scrolls; a second press on the toggle closes it. A column, not a menu, because the dock is at the bottom of the window and its content must be reachable with Tab. What is read and what shows moved from the line of controls to a line under the log, as the YAML editor has: `main, live · 120 of 500 lines · Last 15 minutes · JSON · 2 field filters`. In a dock too narrow for the controls in one line the search field shrinks from 260 px to 160 px, then the controls go on to a second line.
- **The search** is plain text, found whatever its case, or a regular expression between slashes, `/timeout|refused/`, taken as it is written (`plancia_core::Pattern`, on the `regex` crate that kube already builds). An expression that cannot be used says why under the controls and hides nothing.
- **Range.** A log is read for a range: the last 500 lines (the default, as before), the last 5 or 15 minutes, the last hour, 6 or 24 hours, everything, or between two moments that are typed. The range is asked of the API server (`tailLines`, `sinceSeconds`, `sinceTime`), so it reaches as far back as the node keeps the log; choosing one reads the log again from the start. The server knows no end: with one, the stream is read up to the first line written after it, and is not followed. A range without an end is followed from its end; one with an end starts at its first line. Moments are typed in UTC, because the times of a log are the server's UTC timestamps: `10:05` or `10:05:30` of today, or with the day before it, `2026-12-01 10:05` (`logs::moment`). What cannot be read is said under the fields and reads nothing. The newest 10,000 lines are kept, whatever the range.
- **JSON.** With JSON on, a line that is a JSON object shows as its fields (`logs::json`): the level in upper case, the message, then every other field as `name=value`, a value with spaces in quotes; objects inside objects become fields with dotted names, four deep; the time the program wrote itself (`ts`, `time`, `timestamp`, `@timestamp`) is left out, since the log has its own before the line. The level is `danger-text` for an error, `warning` for a warning, `text-muted` for debug; the names of fields are `syntax-key`, as in the YAML view. Numbers as levels are those of pino and bunyan. Other lines show as they are. The Fields column lists the fields of the lines read with how many lines have each, the most frequent first (60 at most); a box leaves a field out of the lines; opened, a field lists its eight most frequent values with their counts, and a press on a value filters on it. Values of one field are alternatives, different fields must all match, and a line that is not JSON does not pass a filter. The filters in force are chips on top of the column, each removed with a press. Values longer than 80 characters and more than 200 distinct values of a field are not counted. Opening Fields turns JSON on. Search, copy and export always work on the text as the container wrote it.
- **Highlights.** A list of rules, each a pattern (as in the search), one of six colours and whether it takes the whole line or only the text found. The colours are the soft tokens of the theme: `warning-soft`, `danger-soft`, `success-soft`, `info-soft`, `accent-soft`, `neutral-soft`, called yellow, red, green, blue, ember and grey in the settings. Where two rules want the same text the first has it; the first whole-line rule that matches gives the line its ground, which runs from edge to edge of the view. The selection shows over a highlight. Highlights mark the line as it shows, so with JSON on they find `ERROR`, not `"level":"error"`. A press on the swatch of a rule steps its colour. At most 20 rules.
- **Saved searches.** The Searches column keeps the search that is on, with the field filters in force, under a name (without one, under what it looks for); a name that exists is replaced. A press on a saved search applies it: its text, its filters, and JSON on when it has filters. The bin removes it.
- **Export.** The `download` button asks where with the desktop's dialog (rfd), offering `<tab>-<UTC date and time>.log`, and writes the lines that show: as text, each with its whole timestamp, its source in a log of several containers and its text as it was written; or, for a name ending in `.jsonl`, `.ndjson` or `.json`, as JSON Lines with `time`, `namespace`, `pod`, `container` and `text` (`logs::export`). A toast over whatever page shows says how many lines went where, or why not.
- **What is kept.** The highlights (`log-highlights`) and the saved searches (`log-searches`) are in the settings file, the same for every log of every cluster, written at every change. The range, JSON, hidden fields and filters belong to the tab and go with it.
- **In the widget.** A line of `plancia_ui::log` carries marks (a range of its text, a colour, a ground) and a ground for the whole line, drawn by the line itself behind its paragraph.
- **Icons.** The set has no icon for saved searches (`bookmark`) or highlights (`highlighter`), so the toggles are words, as Follow and Wrap are; see `docs/icons.md`.
- **Tests.** Unit tests cover the patterns and the highlights, the moments and ranges, JSON fields, the filters, the counting, both export formats and the settings; `crates/plancia-core/tests/ops.rs` reads a log for a range from the fake API server, which now knows `sinceTime` and records the queries; `crates/plancia/src/tests/logs.rs` drives the five features in the window. Dev hook: `PLANCIA_LOG=<step,step>` with `PLANCIA_DETAIL=logs`.

### Where the resource views differ because of iced 0.14

The general differences are in [design-review-1.md](design-review-1.md#where-the-code-differs). For the resource views:

- No text ellipsis: cells are cut by an estimated width, with a tooltip.
- No font features: numbers are set in the monospace face in place of tabular figures.
- Only text fields have focus. The table, the side panel and their rows take keys through the shell's focus regions, and the drawer's edge cannot be focused by itself, so Left and Right act while the side panel has the keyboard and no text field took the key.
- Text can be selected only in an editor widget: the YAML and property values are read-only editors, table cells are not selectable.
- A scrollable cannot keep one column in place, and a row laid out in less room than it needs is squeezed. The table therefore scrolls sideways with a small widget of its own that lays a row out at its full width, moves it and cuts it at the edge of the name column; its scrollbar is drawn by the table. Shift with the wheel reaches the table because the wheel is heard inside the list, before the list's own scrollable.
- A key reaches the pop-ups of a view (namespace checklist, column chooser, row menu) before the shell's shortcuts and the focused region, so one key never acts twice.

### Deferred after design review 1

- The refresh line is static. A travelling line needs a redraw every frame while a refresh runs.
- Dragging a column header to reorder columns.
- In the YAML view: a fill on the hovered line and a fold chip that can be pressed.
- One frame of about 48 ms in most 10 second scroll runs is still unexplained, and was not measured again in M2: the benchmark needs a display that draws, and the machine's screen was locked. It appears with and without changes arriving, at a random point, while building the view stays near 0.04 ms a frame; the benchmark prints which frames were slow.
- Building the view takes about 0.12 ms a frame since the left menu measures its labels with the font to cut them (it was 0.04 ms); with the menu collapsed it is 0.02 ms. A cache of the cut labels would bring it back.

### Measurements

Taken at M1 on the development machine (release build, 1200 by 800 window at scale 1.5, 60 Hz display). The cluster is a three-node k3s 1.36 with 131 pods and 130 kinds; the 5,000 pod figures use the `fake_cluster` example on the same machine, with 50 pods changing every second.

| Measure | Result | Target for 1.0 |
| --- | --- | --- |
| Window visible | 123 to 133 ms after start | under 300 ms |
| First resource list (131 pods), from start | 495 to 548 ms | under 1.5 s |
| API discovery, 130 kinds | 160 to 230 ms | |
| A list of any of the 130 kinds, from subscribing | 113 ms mean, 351 ms at most | |
| 5,000 pods listed, from subscribing | about 450 ms | |
| Scrolling 5,000 live pods, 96 px per frame | 59.8 fps; frame interval p50 16.7 ms, p99 18.0 ms, one frame of 48 ms in 600 | smooth |
| Scrolling 5,000 live pods, 800 px per frame | 59.7 fps; p99 17.8 ms, one frame of 57 ms in 600 | smooth |
| Memory, 131 pods on screen | 112 MB resident | under 150 MB |
| Memory, 5,000 pods on screen | 268 MB resident at M1; 138 to 140 MB at M2; 149 MB at M4, where a pod also keeps its requests and limits | under 150 MB |
| Memory, cluster page with 5,000 pods | 150 MB resident | |
| Cluster page on the real cluster (3 nodes, 131 pods) | 105 MB resident; usage per node within 1 % of `kubectl top nodes` taken a moment later | loads in under 2 s, matches `kubectl top` |

After design review 1 the scroll figures are unchanged: 59.8 to 59.9 fps, p99 17.6 to 18.9 ms, and one slow frame of 46 to 53 ms in six of nine runs (two or three in the others, on a machine busy with other builds). Four runs with no pods changing each showed the same single frame, so it does not come from live updates.

Memory with very long lists was the open point at M1: whole objects were kept as JSON trees, about 27 kB per pod, and the list of 5,000 existed whole for a moment, which the allocator never gave back. Since M2 a pod is kept slim (about 6 kB, of which 1 kB is metadata) and the list is read one object at a time. The M2 figure was taken through X11 at scale 2, where a list of 131 pods is 92 MB; on the real cluster the Nodes list with its pods rolled up is 108 MB.

The time the cluster page takes to load could not be measured in M4: the machine's screen was locked, and without frames the app handles one message a second, so every step of the trace falls on a whole second (page live at 3.1 s, of which the engine's part is the connection at 0.1 s, discovery at about 0.2 s and the lists at about 0.35 s). It has to be taken again with the screen on.

Testing follows the crate split. `plancia-core` is tested against a fake API server in the test suite (no cluster needed); a kind or k3d cluster in CI is still to be added. `plancia-ui` uses the headless testing that iced 0.14 provides. Startup time and memory are measured from M1 onward so regressions show early.

## Risks and open questions

| Risk | Effect | Mitigation |
| --- | --- | --- |
| iced is pre-1.0 and changes its API between releases | Upgrades cost rework | Pin 0.14 and keep all iced code in `plancia-ui` and the app crate |
| Very large lists | Slow scrolling or high memory | Virtualised table built in M1 with the 5,000 pod test, metadata-only watches |
| Terminal widget maturity | Exec and automation output depend on it | Evaluate `iced_term` early in M3, with a plain log-style fallback |
| Helm write actions need the `helm` CLI | Rollback and upgrade are unavailable without it | Read path is native, and the UI states clearly when the CLI is missing |
| Argo CD diff needs its API server | No rendered diff in 1.0 | Show per-resource sync state first and add the diff after 1.0 |
| No metrics-server in a cluster | No usage figures | Show capacity and requests, and mark usage as unavailable |

### Open questions

- [x] Name: decided, Plancia.
- [ ] Platforms: decided. Linux first, then macOS. Windows is not a target unless requested later.
- [ ] iced version: decided. mdedit uses iced 0.14, the same as Plancia, so widgets and theme code can be shared between the two projects.
- [ ] Automations: decided. The four-mode reading of automations is confirmed, with global and per-cluster scope and easy copying between clusters.
- [ ] Licence: decided, GPL-3.0. Plancia is open source, closed-source forks are not allowed, and anyone may sell copies as long as they pass on the source under the GPL. A source-available non-commercial licence was considered and not chosen. A contributor agreement keeps the author free to relicense. The dependencies (kube under Apache-2.0, iced under MIT) are compatible. The name can now be reserved on crates.io and GitHub.
- [ ] Prometheus: decided. A Prometheus connection is in 1.0, as the last feature milestone after everything else works.
