# Plancia user guide

Plancia is a desktop app for looking at Kubernetes clusters and working in
them. It is one native program: no browser inside, nothing to run in the
cluster, and reading a cluster needs nothing else installed. This guide
covers version 1.0 on Linux and macOS.

- [Installing](#installing)
- [Clusters](#clusters)
- [The window](#the-window)
- [The command palette](#the-command-palette)
- [Lists](#lists)
- [One resource](#one-resource)
- [Logs, shells and port-forwards](#logs-shells-and-port-forwards)
- [The cluster's overview](#the-clusters-overview)
- [Helm](#helm)
- [Argo CD](#argo-cd)
- [Flux, cert-manager, the Gateway API and autoscalers](#flux-cert-manager-the-gateway-api-and-autoscalers)
- [Access: who may do what](#access-who-may-do-what)
- [Automations](#automations)
- [Settings](#settings)
- [The system tray](#the-system-tray)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [What Plancia changes, and what it keeps](#what-plancia-changes-and-what-it-keeps)
- [When something is wrong](#when-something-is-wrong)

## Installing

Packages are on the [releases page](https://github.com/niccoloCastelli/plancia/releases).

| System | File | How |
|---|---|---|
| Debian, Ubuntu | `plancia_<version>-1_amd64.deb` | `sudo apt install ./plancia_<version>-1_amd64.deb` |
| Fedora, openSUSE | `plancia-<version>-1.x86_64.rpm` | `sudo dnf install ./plancia-<version>-1.x86_64.rpm` |
| Any Linux | `plancia-<version>-x86_64-linux.tar.gz` | Unpack it and run `./install.sh` (for you alone, under `~/.local`) or `sudo ./install.sh /usr/local` (for everyone). `./install.sh --uninstall` removes it |
| macOS 11 or later | `plancia-<version>-macos-universal.dmg` | Open it and drag Plancia to Applications |

On Linux, Plancia draws with Vulkan (or OpenGL) on Wayland or X11. The
packages install the program, its entry in the applications menu and its
icon, so the task switcher shows the Plancia icon for its window.

The macOS app is not signed with an Apple developer identity. The first
time, macOS refuses to open it: open **System Settings, Privacy &
Security**, and press **Open Anyway** next to the line about Plancia. The
macOS build of 1.0 is compiled by the build service and was not yet tried
on a Mac by hand; the Linux build is the one used every day.

To build it yourself you need Rust 1.95 or newer:

```bash
cargo build --release
```

The program is `target/release/plancia`. `packaging/linux/package.sh` and
`packaging/macos/package.sh` build the packages above.

## Clusters

Plancia reads the clusters of your kubeconfig: the files in `KUBECONFIG`, or
`~/.kube/config`. Login helpers of cloud providers and OIDC logins named in
the kubeconfig work as they do with `kubectl`.

- The **Clusters** page lists every context. Press one to connect. Each
  open cluster keeps its own connection; several can be open at once.
- The **cluster bar** at the far left has a tile for every cluster.
  A press opens or shows it; a right click connects or disconnects it,
  stars it as a favourite, moves it, renames it, opens its settings or
  removes it from view. Ctrl+1 to Ctrl+9 open the first nine, Ctrl+Tab
  goes to the next open one.
- The **Fleet** page (the pulse button under Clusters in the cluster bar,
  View, Fleet, or Ctrl+Shift+F) shows every open cluster side by side,
  the ones with problems first: whether it is connected, how many nodes
  are ready, how many pods fail, how many were OOM-killed, how many are
  pending, CPU and memory in use and asked for, and the version of
  Kubernetes. Pods are those of the whole cluster. A pod that is pending
  is not failing: it is counted on its own. Press a cluster's name for
  its overview, or a figure for its nodes or for its pods filtered to
  the ones counted, in every namespace. Only clusters that are open are
  read.
- **File, Import kubeconfig** adds another file. Only its path is kept;
  credentials stay in the file. Nothing Plancia does changes a kubeconfig
  file, with one exception, the next entry.
- A **right click on a cluster** opens its menu: on its tile in the
  cluster bar, on its row of the Clusters page and on its card of the
  Fleet page. **Hide** takes that one cluster out of the cluster bar and
  the Clusters page at once, with Undo in the toast that says so, and
  changes nothing else: the other clusters of its
  file stay, and Settings lists the hidden ones with a way back. (A whole
  file you added is forgotten in Settings, under the kubeconfig files.)
  **Remove from kubeconfig...** edits
  the kubeconfig file the cluster comes from: the context goes, and with
  it the cluster and the user entry it names, unless another context of
  any of your kubeconfig files still uses them; `current-context` is
  emptied when it named that context. The question before it names the
  file and lists what goes and what stays. The credentials in what is
  removed are lost with it, and there is no undo, so keep a copy of
  anything you cannot get again. The rest of the file is left exactly as
  it was written; a file that is not laid out the way kubectl writes one
  is written again whole, without its comments, and the question says so
  first. On a protected cluster the question wants the cluster's name.
- A cluster's **settings** hold the name and the two letters it goes by in
  Plancia, where its Prometheus is, and how careful Plancia is with it
  (below).

### Protected and read-only clusters

Two settings of a cluster, in its settings and in the menu of its tile, for
the clusters where a slip costs most. Both are Plancia's own: they are kept
in its settings file and change nothing in the cluster or the kubeconfig.

- **Protected** is for production. The tile is drawn in red with a shield
  on its corner (a lock when it is read-only too), and the title bar shows
  **Protected** on every page of the cluster. What is asked before a
  change then comes in two kinds:
  - *The cluster's name, typed exactly as Plancia shows it,* before the
    button can be pressed: deleting anything, draining a node, rolling
    back or uninstalling a Helm release, an Argo CD rollback or a sync
    that prunes (a dry run does not ask), applying edited YAML (the
    server's check, Validate, does not ask), and turning the protection
    off. Enter in the field confirms once the name is right.
  - *A plain question,* with Cancel first: restarting a workload,
    cordoning a node, scaling to zero, renewing a certificate, installing
    a Helm chart, upgrading a Helm release and every run of an automation.
    Cordoning, scaling to zero, installing a chart, upgrading a release
    and an automation that asks nothing else are only asked about on a
    protected cluster.

  Scaling to another number, pausing, suspending, triggering a CronJob,
  uncordoning, Flux's reconcile, pausing an autoscaler
  and stopping an Argo CD operation go on as on any cluster.
- **Read-only** turns every change off. The commands that would change
  the cluster are disabled, with a note or a tooltip that says why: edit
  and apply YAML, delete, scale, restart, pause, suspend, trigger, cordon,
  drain, every Helm and Argo CD action (a refresh included), every run of
  an automation, and shells, since a shell can change anything. Lists,
  logs and port-forwards work as always, the Access view still asks the
  cluster its questions (they change nothing), and automations can still be
  written and saved. The shells that are open close when a cluster is made
  read-only; an automation that is running goes on to its end. Besides the
  disabled commands, Plancia refuses the change itself where it would be
  sent, so nothing reaches the cluster even from a command that was missed.

The title bar shows **Read-only** beside or instead of **Protected**; a
cluster can be either or both. Turning either on is one press. Turning
read-only off asks first: a plain question, or the cluster's name when it
is protected as well. Read-only is not a permission of the
cluster: `kubectl` and other tools with the same kubeconfig can still
change it.

Start Plancia on one cluster with `plancia --context NAME`.

## The window

From left to right: the cluster bar, the **left menu** with the sections of
the open cluster, the page, and the **side panel** of the selected
resource. Shells and logs open in a **dock** under the page.

The left menu follows the grouping of OpenLens: Overview, Nodes, Workloads,
Config, Network, Storage, Namespaces, Events, Helm, Argo CD, Autoscaling,
Access Control, Custom Resources, Automations. In a cluster that has them
installed, Gateway API joins them after Network, and Flux and cert-manager
after Argo CD. Ctrl+B collapses it to icons; drag its edge
to resize it.

**Namespaces.** One choice for the whole cluster, at the foot of the left
menu: all namespaces, or any number of them. Every list follows it.
Ctrl+Shift+N opens the checklist from anywhere.

**Zoom.** Ctrl+= and Ctrl+- make everything larger or smaller, Ctrl+0
goes back to 100%; Ctrl with the wheel does the same. The level is kept.

**Theme.** Follows the system, or light or dark, from the View menu, the
button in the title bar, or Settings.

## The command palette

**Ctrl+K** opens a search field over the window. Type part of a name and
press Enter:

- a **view**: "pods", "ingress", "helm", any kind the cluster serves,
  custom ones too;
- a **cluster**, to open or show it;
- a **namespace**: "Show only kube-system", or "Show all namespaces";
- a **command** of the menus: Settings, Zoom in, Reconnect, the themes;
- what can be done with the **rows selected** in the list: Logs, Shell,
  Restart, Scale, Delete (which still asks), Copy name;
- an **automation**: "Run NAME", on the selected rows if it needs a
  resource;
- a **resource** of the list on screen, by name: Enter selects it and
  opens its side panel.

Several words narrow the search ("pod kube" finds the pods of kube-system).
Up and Down move, Escape closes. The palette is also in the File menu.

## Lists

Every kind has a list that follows the cluster live.

- **Filter** with `/` or Ctrl+F. **Sort** by pressing a column header:
  once for ascending, again for descending, a third time for the list's
  own order. A status sorts with what needs attention first. The other
  tables sort the same way: Traffic paths, the Helm releases and what a
  release installed, the Argo CD Applications and their resources, the
  Access view, the automations, the port forwards, the files of a
  container and the Clusters page. Where rows open into others, each
  level is sorted and nothing leaves the row it is under.
- **Columns** can be resized by their edge, fitted with a double click,
  and shown or hidden with the button at the right of the header. Drag a
  header sideways to move its column: a line shows where it will go, and
  Escape gives up. The name stays first. The layout is kept for each
  kind; Reset columns, the last row of that button's list, brings back
  the columns as they come.
- **The other tables** resize the same way, by the edge of a header and
  with a double click to fit: Traffic paths, Helm, Argo CD, Access, the
  automations, the port forwards, the files of a container and the
  Clusters page. Their widths are kept for each table. In the files of a
  container and the Resources tab of an Application the name takes what
  is left, so an edge there resizes the column at its right.
- **Select** with a press, Ctrl and Shift for several, Ctrl+A for all, or
  the arrow keys.
- **Expand** a row with its chevron, or Right: a Deployment shows its
  ReplicaSets, their pods and their containers; a Service or a Node its
  pods; a pod the ConfigMaps, Secrets, claims and node it uses. A closed
  row says how the pods under it stand ("3/4", "1 CrashLoopBackOff"), and
  carries a badge when one was OOM-killed.
- The **right button** (or the menu key) opens the row's menu: copy the
  name or a `kubectl` command, logs, shell, scale, restart, pause, trigger
  a CronJob, cordon and drain a node, your automations, delete. What
  removes or moves things asks first, naming the objects.

While the pointer is on a list its rows do not move: new ones wait behind
an "N new" line.

### Saved views

A **saved view** is a list as you arranged it, under a name: the
namespaces chosen, the filter, and the columns with their order, widths
and sort.

- The **Views** button in the header of a list, after the namespaces
  (Ctrl+Shift+B), opens the saved views of that kind. **Save as new
  view…** keeps the list as it is now; under a name the kind already has,
  the button says **Replace view**.
- Choosing a view arranges the list in one step. Every view of the
  cluster is also in the **Views** group of the left menu and in the
  command palette, and from there it first goes to its list.
- When you change the list afterwards the button says **modified**.
  **Save changes** updates the view; choosing the view again puts the
  list back.
- **Rename…** and **Delete view…** act on the view that is applied.
- A view belongs to the cluster you saved it in. **In every cluster**
  makes it available in all of them (and back). Namespaces another
  cluster does not have are left out there, and Plancia says which.

### Pinned resources

**Pin** keeps one object at hand: a pod, a Deployment, a ConfigMap, a
custom resource, a Helm release. Pin from the row's menu or with the pin
button of the side panel; Unpin is in the same places.

Pinned objects are listed in the **Pinned** group at the top of the left
menu, for each cluster, with their namespace and how they stand. A press
goes to the object's list and opens its side panel; the right button (or
the menu key) on a row has **Unpin**. The group lists eight and keeps the
rest behind an "N more" row. An object that was deleted stays in the
group, marked **missing**: pressing it asks whether to unpin it, and it
is found again if it comes back under the same name.

Pins are not favourites: the star marks a cluster, the pin one object.

## One resource

Enter, or a press on a row, opens the **side panel**: properties, labels,
annotations, conditions, the events about the object, what it is related to
(owners, what it names, what uses it), and its usage history where the
cluster has Prometheus.

- **YAML** shows the object; Edit lets you change it. **Validate** asks the
  server to check without storing anything; **Apply** replaces the object.
- ConfigMaps and Secrets list their data. A Secret's values show only when
  you ask: the eye of a key shows that value, **Show all** shows them all,
  and the copy button takes the decoded value whether it shows or not.
  They hide again when the panel closes or shows another object, and when
  the window goes to the tray. A hidden value is always eight dots,
  whatever its length. A value whose last character is a line break says
  "Ends with a line break" under it.
- **Edit values** on a Secret edits them decoded. Each key has a field for
  its name and one for its value, which can have several lines and is
  hidden until its eye is pressed. **Add key** adds one; a key that is not valid, or is there twice, says so
  under its field, and **Save** stays off until every key is right and
  something has changed. The bin marks
  a key as removed: it stays in its place, struck out, with **Undo**, and
  goes when you save. A value that is not text (a keystore, a binary key) says its size
  and is kept exactly as it is, also under a new key name. **Save** sends
  only what changed, in base64. Leaving the Secret with changes that are
  not saved (another row, closing the panel, another view) asks first
  ("Discard the changes to Secret NAME?"). If the Secret changed in the cluster while
  you were editing, nothing is saved and **Load the latest** starts over
  from it. A Secret owned by something else (an ExternalSecret, a
  certificate) says so: its owner may write the values again.
- Drag the panel's edge to make it wider. Escape closes it.

### Creating resources

**Create resource** is in the Cluster menu, behind the + of a list's
header, in the command palette, and on Ctrl+N. It opens as a tab of the
dock under the page, beside the logs and shells, so the cluster stays in
reach while you write: you can select rows, read the side panel and even
edit another object's YAML at the same time. The tab has an editor on a
starter template; the list beside it has one for each common kind
(Deployment, StatefulSet, DaemonSet, Job, CronJob, Service, Ingress,
ConfigMap, Secret, PersistentVolumeClaim, Namespace, ServiceAccount,
HorizontalPodAutoscaler), filled in with the namespace your lists are
limited to, or `default` when that is not exactly one.

- **A file.** Drop a `.yaml`, `.yml` or `.json` file on the window, or use
  **Open file**: its text goes into the same editor. A file can hold
  several documents separated by `---`, a `List`, or a JSON array.
  (Dropping needs a desktop that hands files to the window; on some
  Wayland sessions it does not, and Open file is the way.)
- **Validate** asks the server to check every document and stores nothing;
  it says how many would be created and how many, existing already, would
  be updated. **Apply** sends them one after the other, in the order of the
  text: an object that does not exist is created, one that exists is
  changed to what the text says (a server-side apply under the name
  `plancia`). Before it changes anything that exists it asks, naming how
  many ("Update 1 existing object?"). Any kind
  the cluster serves works, custom ones too. Each document gets a line
  saying what happened, or why the server refused it, and that reason is
  marked in the editor where the document starts. **Open** on a line goes
  to the object in its list. A document that fails does not stop the
  others.
- **Your own templates.** **Save as template** keeps the text under a name
  in `~/.config/plancia/templates/`; it then shows under My templates,
  where the bin deletes it after asking. Write `{{namespace}}` where the
  namespace of the view should go.
- The tab closes as any tab of the dock (its x, Ctrl+W). While its text is
  as the template or the file left it, it closes at once; once you have
  typed in it, it asks first ("Discard the text?"). Escape never closes
  it. Ctrl+S in the editor is Apply.
- Your own templates are listed above the starters, each with the icon of
  the kind of its first object.
- The dock's edge, its collapse and its maximise button give the editor
  more or less room; **Open** on a line of results shows the object in the
  page above and leaves the tab where it is.
- On a protected cluster Apply asks for the cluster's name. On a read-only
  one nothing is created: the +, the menu row and the command are off and
  say why.

## Logs, shells and port-forwards

- **Logs** of anything with containers: a pod, or every pod of a workload.
  Follow, search, the previous run of a container, one container or all.
  Text can be selected and copied, with Ctrl+C and Ctrl+A or from the
  menu of a right click (Copy, Select all). More under
  [The log viewer](#the-log-viewer).
- **Shell** opens a terminal in a container of a pod.
  Select text with the pointer (a double click takes a word, a triple
  click a line) and copy it with Ctrl+C or Ctrl+Shift+C; Ctrl+Shift+V
  pastes. With nothing selected Ctrl+C interrupts the program, as in any
  terminal. A
  right click opens a menu with Copy, Paste, Select all and Clear. Copied
  text keeps its lines, tabs and spacing; Clear empties the screen and
  what scrolled away and keeps the prompt.
- **Files** opens the files of a container of a pod: one directory at a
  time, with Up, a path you can type, and Refresh. A press on a
  directory goes into it; a press on a small text file shows it. More
  under [Files of a container](#files-of-a-container).
- **Shell on node** (the menu of a node's row, and its side panel) opens
  a root shell on the node. More under
  [A shell on a node](#a-shell-on-a-node).
- All of these open as tabs of the dock under the page and stay open while you
  look at something else. Ctrl+W closes the tab on screen (Ctrl+Shift+W
  while typing in a shell), Ctrl+PageUp and Ctrl+PageDown move between tabs.
- **Forward** in the side panel of a pod or of a Service forwards one of
  its ports to this computer, on a free local port that only this computer
  can reach. While it runs, the port shows its local address with buttons
  to open it in the browser, to stop it and to save it. A forward to a
  Service goes to one of its ready pods.
- **Port forwards**, under Network in the left menu, lists every forward
  of the cluster, saved or running: its target, its local address, how it
  stands (Active, Starting, Retrying, Failed with the reason, Stopped) and
  whether it starts by itself. The buttons act on the selected row: Start
  or Stop, Open in browser, Copy address, Save, Edit, Delete. With the
  keyboard in the list: Up and Down move, Enter opens the forward in the
  browser (or starts it), Space starts or stops it, Delete deletes it.
- **A saved forward** starts by itself every time the cluster connects,
  unless you turn that off in Edit. Edit also gives it a name, a fixed
  local port, and says whether the browser opens it as http or https
  (https is assumed for port 443, ports ending in 443 such as 8443, and
  ports named https). A fixed local port is the only one tried: when
  another program has it, the forward shows Failed and says so.
- A forward whose pod goes away keeps its local port, waits (1 second,
  then twice as long each time, 30 seconds at most) and looks for a pod
  again; meanwhile it shows Retrying. Forwards stop when the cluster is
  disconnected or its tab is closed.

### Files of a container

Plancia lists and copies files the way `kubectl cp` does: by running `ls`
and `tar` in the container. Nothing is installed there. An image without
`ls` is listed by its shell alone (names only); an image with neither, as
distroless images are, cannot be browsed, and the tab says so.

- **Download** at the end of a row copies a file or a whole directory to
  this computer: you choose the file to save to, or the folder a
  directory goes into. The arrow beside the path downloads the directory
  on screen.
- **Upload files…** and **Upload folder…** copy from this computer into the
  directory on screen. A name that is already there is replaced, and
  Plancia asks first, naming it.
- With the keyboard in the dock: Up and Down (Page Up, Page Down, Home,
  End) move through the list, Enter goes into a directory or shows a
  file, Backspace or Alt+Up goes up one directory, Ctrl+L goes to the
  path field, and Escape there puts the current path back.
- A file larger than 1 MiB, or one that is not text, is not shown: its
  eye is greyed and says so. Download it instead.
- A copy shows how far it is and can be cancelled; what had arrived by
  then stays. Closing the tab stops its copies.
- What comes out of a container is unpacked with care: nothing is written
  outside the folder you chose. Links that point outside it (the
  certificates under `/etc/ssl/certs` usually do) are left out, and the
  line of the copy says how many.
- Uploading changes the container: it is off on a read-only cluster, and
  a protected cluster asks before each upload. Browsing and downloading
  work on both.

### A shell on a node

**Shell on node** starts a small privileged pod on the node and enters
the node through it, so the shell is root on the node itself. Plancia
asks before it does; on a protected cluster it asks for the cluster's
name. The pod is deleted when the shell ends, when its tab is closed and
when Plancia quits. Should Plancia be killed, the pod stops by itself
after twelve hours and is removed the next time a node shell is opened.

The pod's image (`docker.io/library/alpine:3` unless you name another)
and namespace (`kube-system`) are in the Settings, under Shell on a node.
Name an image from your own registry where the nodes cannot pull from
Docker Hub; it needs `nsenter` and `sleep`. A read-only cluster has no
node shell.

### The log viewer

The line above a log has its controls; the line under it says what is read
and how much of it shows.

- **Search** keeps the lines that contain what you type, whatever its
  case. Between slashes it is a regular expression: `/timeout|refused/`.
- **Range** chooses what part of the log is read: the last 500 lines (the
  default), the last minutes or hours, everything, or between two moments
  you type. Times are those of your computer's clock, as the times before
  the lines are: `10:05` for today, `2026-12-01 10:05` for another day.
  Without an end the log is followed. Choosing a range reads the log
  again; the newest 10,000 lines are kept.
- **JSON** shows lines that are JSON objects as their fields:
  `WARN slow request path=/cart took=1.5`. **Fields** lists the fields
  found. Untick one to leave it out of the lines; open one to see its most
  frequent values, and press a value to keep only the lines that have it.
  Values of the same field are alternatives; different fields must all
  match. The filters in force show on top of the column: press one to
  remove it.
- **Highlights** colours what matches a rule: a pattern (as in the
  search), a colour (press the swatch for the next one) and whether the
  whole line is coloured or only the text found. The first rule that
  matches wins. Highlights are the same for every log and are kept.
- **Searches** saves the search that is on, with its field filters, under
  a name, and applies a saved one with a press. They are kept too.
- The **download** button beside Copy saves the lines that show to a file
  you choose: text with full timestamps, or JSON Lines if the name ends in
  `.jsonl`, `.ndjson` or `.json`.
- The time before a line is local time. A saved file, and the lines that
  Copy takes, keep the server's full timestamp in UTC
  (`2026-12-01T10:00:00.123456789Z`).

## The cluster's overview

The first page of a cluster says whether it is healthy, how full it is and
what is wrong: the API server's readiness checks, nodes, a honeycomb with
one cell for each pod, CPU, memory and pods against what can be allocated
(requests, limits and, from metrics-server, usage), a list of problems with
OOM kills first, and the pods, workloads and namespaces that use the most.

Where the cluster runs **Prometheus**, CPU and memory are drawn over the
last hour, 6 hours, 24 hours or 7 days, here and in the side panel of a
Node, a Pod or a workload. Plancia finds Prometheus among the Services and
asks it through the API server; a cluster's settings can name an address or
a Service instead, give a login for an address, or turn it off.

## Helm

The Helm section lists the releases of the cluster, read from Helm's own
Secrets, so it needs no `helm` command: chart and versions, history, the
values you supplied and those the chart computes with, the manifest, the
notes, what the release installed and how that stands now, and the
difference between two revisions, and its hooks with how the last run of
each ended. A big release (megabytes of chart, a manifest of tens of
thousands of lines) is read in the background: its row says "Reading…"
and its panel shows a spinner for a moment, while the rest of the window
goes on working. Install, roll back, upgrade and uninstall run the `helm`
command when it is installed.

**Install a chart** opens a page in three steps, with the command Helm
will be given at its foot.

- **Chart.** Give the chart as `helm install` takes it: a chart of a
  repository (`repository/chart`), an `oci://` reference, a folder, an
  archive or a URL. The repositories are the ones you added to Helm, on
  this page or with `helm repo add`; add, remove and update them here,
  search them, and press a chart to take it at its newest version. A chart
  of a repository offers its versions as a list; for anything else type
  the version, or leave it empty for the newest. Then the name of the
  release and its namespace, which Helm creates if you tick so, and two
  options: run the chart's hooks (on unless you take the tick away) and
  wait until what is installed is ready.
- **Values.** Write the values that differ from the chart's own. **The
  chart's** shows the ones it comes with, comments and all, to read and
  to copy from.
- **Preview.** Helm renders the chart with your values and changes
  nothing: the values the chart would compute with against the ones it
  comes with, the manifest, and the hooks, each with the moments it runs
  at. A preview made before you changed something says so.

**Next** leads from one step to the next, and arriving at the Preview
asks Helm for it. **Install** runs the command from any step; Ctrl+S in
the values does the same. When it is done the page closes on the new
release. When Helm refuses, what it said stays on the page and nothing
you filled in is lost. Leaving the page with values you wrote asks first.

Removing a repository asks first: it is removed from Helm on your
computer, for the `helm` command in a terminal too.

### While Helm runs

An install, an upgrade, a rollback and an uninstall are followed on a
page of their own, from the moment they start:

- how long Helm has been running, and whether it ended well;
- **what holds it back**, at the top, when something does: an object that
  cannot be deleted because a finalizer keeps it (with the finalizer's
  name: it stays until whatever set the finalizer takes it away, or you
  remove the finalizer from the object), a workload whose pods cannot
  pull their image or keep crashing, a hook that has not ended;
- the objects of the release as they are in the cluster right now, with
  the chart's hooks, each line opening into what is under it;
- what Helm says, line by line. The text can be selected and copied:
  Ctrl+C, Ctrl+A, or the menu of a right click.

The arrow goes back to the releases while the command runs; a strip
above them leads back to it. When Helm fails the page stays with what it
said. After an uninstall it stays as long as objects of the release are
still in the cluster, which is where a finalizer shows: Helm reports the
release as uninstalled, and the object is still there.

Helm runs as a command of Plancia, so closing Plancia ends it, and a
command cut off halfway can leave its release pending, which blocks later
upgrades. The page says so while a command runs, and quitting then asks
first, from the menu, the window and the tray alike.

**Upgrade**, in a release's Summary, is the same page for that release.
Helm does not record where a chart came from, so give the chart again
each time. The preview is set against the release as it is: what would
change in the computed values and in the manifest.

**Private repositories and registries.** A repository that wants a login
gets it when you add it: under its name and address, type the user name
and the password (or token). A registry that charts are pulled from with
`oci://` gets its login under **Registry logins**: its host, a user name
and a password. A repository or a registry Plancia keeps the login of
shows a lock and "Signed in as" with the user name; the password is never
shown again. **Change login** on its line takes another user name or
password, for one that ran out; **Add login** gives one to a repository
that has none.

Plancia keeps these logins itself, in the system keyring with its other
logins, and not in Helm's files. Each time it runs `helm` it lends them to
that one command: it writes a copy of Helm's repository list and registry
credentials with the logins in it to a folder only you can enter (in
memory, under the session's runtime folder, where there is one), points
the command at the copy and removes it when the command ends. A password
is never among the command's arguments, never in the command shown on the
page, and is taken out of whatever Helm prints. The user name of a
repository being added is the one thing that shows among the arguments,
for the moment `helm repo add` runs.

The `helm` command in a terminal does not have these logins: for a
repository added here it knows the name and address only. Logins you gave
Helm yourself, with `helm repo add --username` or `helm registry login`,
stay where Helm keeps them and work in Plancia as before. Removing a
repository removes the login Plancia kept for it; removing a registry's
login asks first.

## Argo CD

The Argo CD section lists the Applications of the cluster with their sync
and health, read from Argo CD's custom resources with cluster access alone.
An Application shows its source and destination, its resources, its last
operation and its history, and can be synced (all or some resources,
pruning, dry run), refreshed, stopped and rolled back.

The **Diff** tab of an Application shows what a sync would change: every
resource that is not as Argo CD wants it, with its lines. After a minus is
what the cluster has, after a plus what a sync brings. A resource that is
not in the cluster yet reads "Not in the cluster", one that is no longer
in the source "Not in the source"; that one is shown folded, with a
sentence in place of its lines, since a sync with pruning deletes all of
it. A press on the arrow before a resource folds its lines away or brings
them back, and the button at the end of its line copies them. Long lines
do not break: each block scrolls sideways. **F8** goes to the next
difference and **Shift+F8** to the one before. The diff is the comparison
Argo CD makes itself: what Argo CD was told to ignore is not in it, and
the values of a Secret are replaced by marks. It is read again when the
Application changes, and **Read again** reads it at once.

This is the one thing that cluster access alone does not give: the diff
is read from Argo CD's own API server, and that server wants a login of
an Argo CD account. Give it in the cluster's settings, under **Argo CD**:
a token (for example from `argocd account generate-token`), or a user
name and password. Plancia finds the server among the Services of the
cluster (by the label `app.kubernetes.io/name=argocd-server`) and talks to
it over a connection through the cluster, as a port-forward does but
without opening a port on your computer. The login is sent only there.
The tab only reads, so it works on a read-only cluster.

## Traffic paths

**Traffic paths**, under Network in the left menu, shows how traffic
reaches your pods. Every Ingress and every Gateway API route of the
namespaces you chose is a line. Open it to see, for each host and path,
the Service it sends to with its port, and open a Service to see the pods
behind it and whether each is ready. A route also says which Gateway and
listener it is attached to, also when it reaches them through a
ListenerSet, and a host with TLS declared reads `https://`.

What is broken is said in the Status of its line, and in a badge on the
closed line above it: a
Service that does not exist, a port the Service does not have, a Service
with no endpoints or with none ready, a selector that matches no pods, a
route to a Service of another namespace that no ReferenceGrant allows.
**Only problems** keeps the lines with something wrong, and the filter
looks at names, hosts, paths and Services. A press on a line opens that
object in its list, with its side panel. The view only reads.

The list of Services has an **Endpoints** column that warns of a Service
without endpoints. The side panel of a Service says which Ingresses and
routes reach it, and that of an Ingress or a route shows its path.

## Flux, cert-manager, the Gateway API and autoscalers

Each of these is a section of the left menu with a list for every kind,
and its rows open like any other: into what they lead to, to any depth.
Flux, cert-manager and Gateway API show only in a cluster that serves
their kinds; Autoscaling is always there, with KEDA's kinds where KEDA is
installed. Everything is read from the custom resources, with cluster
access alone.

- **Flux.** Kustomizations, Helm releases, the sources (Git and OCI
  repositories, Helm repositories and charts, buckets) and, where
  installed, the kinds of image automation and notification. A row says
  Ready, Reconciling, Stalled or Suspended, its revision, the controller's
  last message and when that changed. A source opens into the
  Kustomizations and Helm releases that read it; a Kustomization into what
  it applied (its inventory), a Helm release into what it installed, each
  with its own status and tree. The side panel of a Kustomization lists
  its whole inventory. The row menu has Reconcile, Reconcile with source,
  Suspend and Resume; Suspend asks first, as it does for a CronJob and
  a Job.
- **cert-manager.** Certificates with their state, when they expire, their
  DNS names, issuer and Secret. One that has expired is red; one that is
  past its renewal time and was not renewed is amber. A Certificate opens
  into its requests, their ACME orders and challenges, its Secret and its
  issuer; an issuer opens into the Certificates that name it. Renew, in
  the row menu, asks first and then has cert-manager issue the
  certificate again, as `cmctl renew` does.
- **Gateway API.** A Gateway class opens into its Gateways, a Gateway into
  its listeners, a listener into the routes attached to it, from whatever
  namespace, and a route into its Services and their pods. Rows say
  Accepted, Programmed or the reason they are not; the side panel of a
  Gateway has every listener with its conditions, that of a route every
  parent with the Gateway's answer, and the backends.
- **Autoscaling.** A HorizontalPodAutoscaler shows its target, each metric
  as its reading against its target (`cpu 43%/80%`), the replicas it has
  and wants, and whether it is at its maximum or cannot scale. A KEDA
  ScaledObject shows its triggers and whether it is Active, Idle, on its
  Fallback or Paused; it opens into the autoscaler KEDA made for it and on
  to the workload. Pause autoscaling, after a question, and Resume autoscaling set
  and remove KEDA's `autoscaling.keda.sh/paused` annotation.

## Access: who may do what

**Access**, under Access Control in the left menu, shows what a service
account, a user or a group may do in the cluster, and answers whether it
may do one thing. It only reads and asks: nothing in it changes the
cluster, so it works on a read-only cluster too.

- **Who.** Choose Service account, User, Group or Me. A service account is
  picked by namespace and name from the ones the cluster has; a user or a
  group is typed, as the cluster knows it (`jane@example.com`,
  `system:masters`). Me is whoever your kubeconfig is to the cluster,
  shown with its groups. From a service account, **Check access** in its
  row menu or its side panel goes straight here; the side panel of a pod
  has the same for the service account the pod runs as.
- **What it may do.** The list is worked out from the roles and bindings
  of the cluster: every binding that names the subject, or a group it is
  in (a service account is always in `system:serviceaccounts`, in the
  group of its namespace and in `system:authenticated`; a user in
  `system:authenticated`). It is grouped by where a grant holds,
  **Cluster-wide** first, then each namespace, and under that by resource,
  written as kubectl writes it (`pods`, `pods/exec`, `deployments.apps`,
  `*.*` for everything). Each line has the verbs, after the resource the names it
  is limited to if any ("only app-config"), and the role and binding that
  grant it. A resource that
  several roles grant opens into them, each with the verbs it gives. The
  filter narrows the list by resource, verb, role or binding.
- **Marks.** The Risk column marks what should not go unnoticed, with a
  warning mark and a word for how serious it is: **Dangerous** for
  `cluster-admin`, full access to everything, the right to grant oneself
  more (`escalate`, `bind`) and to act as someone else (`impersonate`);
  **Risky** for reading every secret, exec into pods and a wildcard on a
  whole API group. A binding whose role does not exist is listed too, as
  "Role not found" with the mark of something unknown: it grants nothing.
- **Open role, Open binding** show in the header while the selected line
  has one, and go to it in its list with the side panel open.
- **Can it...?** Choose a verb, type a resource (`pods`, `pods/exec`,
  `deployments.apps`, or a path such as `/healthz`), optionally a
  namespace and a name, and press Check, or Enter in any of its fields;
  Escape takes the answer away. This question goes to
  the API server, whose answer is the one that counts: **Allowed** or
  **Denied**, with the reason it gives and the roles that grant it. The
  list above knows the roles only; a cluster may have other ways to
  allow something (a webhook, a cloud provider's permissions), and then
  the answer says that no role grants it.
- **When you may not read the roles.** Reading roles and bindings takes
  permissions of its own. What could not be read is said above the list,
  which is then incomplete; a service account can be typed when the
  accounts cannot be listed; and the question still works. For Me, when
  nothing can be read, the list is what the API server reports as your
  rules in one namespace, without the roles they come from.
- **Opening lines.** A scope, and a resource that several roles grant,
  open and close when pressed; they are groups, not objects, and do
  nothing else.
- **Keyboard.** With the list in focus: Up, Down, Home and End move, Right
  and Left open and close a line, Space does either, Enter goes to the
  line's role (or its binding), and `/` goes to the filter. Enter in the
  field of a user or a group goes on to the question.

Asking as someone else needs the right to create access reviews, which
administrators have; without it the question about another subject is
refused by the cluster and the view says so. Asking about yourself always
works.

## Automations

An automation is a saved command that runs on a resource or on the cluster:
on this computer with the cluster and namespace set, in a container of a
Pod, in a temporary Pod that is removed afterwards, or in a debug container
added to a Pod. Each is a YAML file under `~/.config/plancia/automations/`,
for every cluster or for one. They are in the menu of the rows they apply
to and in the command palette; every run is recorded. The format, with
examples, is in [automations.md](automations.md).

Text can be copied from a run. While it goes on its terminal is a shell's:
select with the pointer, Ctrl+C or Ctrl+Shift+C copies, and a right click
opens Copy, Paste, Select all and Clear. Once it has ended, what it wrote
can be selected and copied the same way, with Ctrl+C, Ctrl+A or the menu
of a right click.

## Settings

**File, Settings** (Ctrl+,) holds what applies to the whole app; each
change applies at once.

| Setting | What it does |
|---|---|
| Theme | Follow the system, light, or dark |
| Kubeconfig files | Files read besides `KUBECONFIG` or `~/.kube/config` |
| Automations, runs at a time | How many runs go at once when an automation is started on several resources |
| Shell on a node | The image and the namespace of the pod a node shell runs through |
| Window | Whether closing the window keeps Plancia running in the system tray, or in the menu bar of macOS |
| Hidden clusters | Clusters you hid, to show again |

They are kept in `~/.config/plancia/settings.toml` (under
`$XDG_CONFIG_HOME` when that is set), with the layout of the window, your
favourites, the namespaces chosen for each cluster and the columns of each
kind. The file can be edited by hand while Plancia is closed.

## The system tray

On Linux, closing the window leaves Plancia running with an icon in the
system tray: the clusters stay connected, and logs, shells, port-forwards
and automations go on. A press on the icon brings the window back; its menu
has **Show Plancia** and **Quit**. File, Quit and Ctrl+Q always quit.

Turn this off in Settings, under Window: closing the window then quits. On
a desktop without a system tray (GNOME without the AppIndicator extension,
which Ubuntu includes) closing the window quits as well, and Settings says
so.

On macOS the icon is in the menu bar, and its menu has **Show Plancia** and
**Quit**. A press on the Dock icon brings the window back as well. Cmd+Q
always quits.

## Keyboard shortcuts

Help, Keyboard shortcuts (Ctrl+/) lists them in the app. On macOS, Ctrl is
Cmd, except Ctrl+Tab.

| Keys | What they do |
|---|---|
| Ctrl+K | Command palette |
| Ctrl+1 to Ctrl+9 | Open that cluster of the cluster bar |
| Ctrl+Tab | Next open cluster |
| Ctrl+Shift+F | Fleet: every open cluster side by side |
| Ctrl+B | Collapse or expand the left menu |
| Ctrl+Shift+N | Namespace checklist |
| Ctrl+Shift+B | Saved views of the list |
| Ctrl+N | Create resource, from a template or a YAML file |
| `/` or Ctrl+F | Filter the list |
| Tab, Shift+Tab (F6, Shift+F6) | Next or previous part of the window |
| Arrow keys | Move in what has the keyboard; Right and Left open and close a row |
| Enter | Open the side panel of the row |
| Escape | Close what floats, then the side panel, then clear the selection |
| Del | Delete the selected rows (asks first) |
| Ctrl+A | Select every row |
| Ctrl+Shift+[ and ] | Fold and unfold the YAML block at the caret |
| Ctrl+W | Close the tab of the dock on screen |
| Ctrl+PageUp, Ctrl+PageDown | Previous or next tab of the dock |
| Ctrl+=, Ctrl+-, Ctrl+0 | Zoom in, zoom out, back to 100% |
| Ctrl+, | Settings |
| Ctrl+/ | Keyboard shortcuts |
| Ctrl+Q | Quit |

## What Plancia changes, and what it keeps

Browsing only reads: get, list and watch. Plancia changes a cluster only
when you ask it to with one of the actions above, or by running an
automation you wrote, and it asks before anything that removes or moves
things.

On this computer it keeps, under `~/.config/plancia/`:

| File or folder | What |
|---|---|
| `settings.toml` | The settings, with the highlights and the saved searches of logs, and for each cluster its saved port forwards, saved views and pins |
| `logins.toml` | Only where the system keyring cannot be used: logins for Prometheus at an address, for Argo CD and for Helm's private repositories and registries, readable by you alone, not encrypted |
| `automations/` | Your automations |
| `templates/` | The templates you saved in Create resource |
| `runs/` | The records of the last 200 runs of automations |

Logins (the password or token of a Prometheus at an address) are not in
that folder: they are in the system keyring, as one entry named **Plancia
logins**. That is the Secret Service on Linux (GNOME Keyring, KWallet,
KeePassXC) and the Keychain on macOS. A `logins.toml` written by a version
before this one is moved into the keyring the first time Plancia starts,
and removed once the keyring holds what was in it. Where there is no
keyring, or it stays locked, Plancia goes on using `logins.toml` as before;
**Settings**, under Files, says where the logins are and why. Starting
Plancia with `PLANCIA_KEYRING=off` keeps them in the file on purpose.

The values of Secrets are never written there, nor to any log.

It sends nothing anywhere but to the clusters you open, and to a Prometheus
you gave an address for.

## When something is wrong

- **The window does not open, or is blank.** Plancia uses Vulkan when a
  driver is installed. Start it with `WGPU_BACKEND=gl plancia` to use
  OpenGL, or `ICED_BACKEND=tiny-skia plancia` to draw without the graphics
  card.
- **No icon in the task switcher on Wayland.** The desktop takes it from
  the installed application entry: install a package, or run `install.sh`.
- **No tray icon.** The desktop needs the StatusNotifier protocol: on GNOME
  that is the AppIndicator extension. Without it closing the window quits.
- **A cluster does not connect.** The Clusters page and the cluster's page
  say why. `plancia --check --context NAME` tries the same connection
  without a window and prints the server's version and the namespaces.
- **The login command of a cluster is not found.** A kubeconfig may name
  a command that logs in (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`...).
  Opened from the Finder, the Dock or a desktop launcher, Plancia asks
  your login shell for its `PATH` and looks there, then in the usual
  places (Homebrew, `~/.local/bin`, the Google Cloud SDK...). The error
  names the command and the folders it was looked for in. If the command
  is somewhere else, write its full path in the kubeconfig, or start
  `plancia` from a terminal where the command works.
- **Install, roll back and upgrade are disabled in Helm.** They need the
  `helm` command on the `PATH`, which is found the same way.
- **No usage figures.** They come from metrics-server; history comes from
  Prometheus. Without them capacity and requests still show.
- **Slow start.** `PLANCIA_TRACE=1 plancia` prints how long each step of
  starting took.

Bugs and ideas: <https://github.com/niccoloCastelli/plancia/issues>.
