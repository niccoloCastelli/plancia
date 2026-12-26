# Changelog

## Unreleased

- A table stays where it was scrolled to. Scrolled down, it went back to
  its top whenever the page around it changed: a row was selected and the
  side panel opened or closed, a menu opened over the list (a row's, the
  columns', More actions, the saved views), the line that says new rows
  are waiting came or went, several rows were selected, a notice showed.
  That holds for every table: the lists of resources, Helm releases and
  the resources of a release, Argo CD Applications, Traffic, Access,
  Port forwards and Automations.
- The Access, Port forwards and Automations tables show all their rows
  when scrolled: past the first screenful and a few rows more, the rows
  were not drawn.

## 1.3.2

The two macOS fixes of this release, the login command's `PATH` and the
menu bar icon, have not yet been tried on a real Mac: they were built and
tested on Linux, and the macOS code is compiled in CI only. The menu bar
icon is made at every start on macOS, because staying in the menu bar is
on by default, so a fault in it could show when Plancia starts and not
only when its window is closed.

- A cluster whose kubeconfig logs in with a command (`aws`,
  `gke-gcloud-auth-plugin`, `kubelogin`...) connects when Plancia is
  opened from the Finder, the Dock or a desktop launcher. Started that
  way it has not the `PATH` of a terminal (on macOS no Homebrew, no cloud
  SDK), so the command was not found: "unable to run auth exec: No such
  file or directory". Plancia now asks the login shell for its `PATH`,
  without holding up the window, adds the usual places of command-line
  tools, and gives it to what it starts: the login command, `helm`, and
  the terminals of shells and automations. Started from a terminal it
  uses the `PATH` it has, as before.
- When the login command cannot be started the error names it and the
  folders it was looked for in, with the kubeconfig's hint on how to
  install it when there is one.
- On macOS, closing the window keeps Plancia running with an icon in the
  menu bar, as it does in the system tray on Linux: clusters stay
  connected, and logs, shells, port-forwards and automations go on. The
  icon's menu has Show Plancia and Quit, and a press on the Dock icon
  shows the window again as well. Settings, Window turns this off. Before,
  closing the window quit the app.
- A cluster can be removed from its kubeconfig file: **Remove from
  kubeconfig...**, the last row of a cluster's menu. It takes the context
  out of the file it comes from, with the cluster and the user entry it
  names when no other context of any kubeconfig Plancia reads still uses
  them, and empties `current-context` when it named that context. The
  question before it shows the file on a line of its own and lists what
  is removed, what is kept and why; a protected cluster wants its name typed first. The rest of the
  file stays as it was written, comments included. A file that is not laid
  out as kubectl writes it (JSON, say) is written again whole, and the
  question says so. A file that changed while the question stood is left
  alone. This is the only thing in Plancia that edits a kubeconfig file,
  and it cannot be undone.
- **Remove** in a cluster's menu is now **Hide**, and always hides that
  one cluster, at once: a toast says so and offers Undo, and Settings
  shows hidden clusters again. Before, for a cluster of a kubeconfig file
  added in Plancia it took the whole file out, with every cluster in it;
  a file is still forgotten in Settings.
- The menu of a cluster, which its tile in the cluster bar has, also opens
  with the right button on a row of the Clusters page and on a card of the
  Fleet page.
  The row or the card keeps its highlight while its menu is open.

## 1.3.1

- Text can be copied from the terminal of an automation's run: a right
  click opens the menu a shell has (Copy, Paste, Select all, Clear).
- What a run of an automation wrote, once it has ended, and what Helm
  says while a command runs can be selected with the pointer and copied:
  with Ctrl+C, with Ctrl+A for all of it, and from a menu on the right
  button (Copy, Select all). Before, they were text that could not be
  selected.
- In every terminal (a shell in a container, a shell on a node, the run
  of an automation) Ctrl+C copies the selected text and lets the
  selection go; with nothing selected it stays the interrupt it is.
  Ctrl+Shift+C copies as before.
- The columns of every table can be resized, not only those of the
  resource lists: Traffic paths, the Helm releases, the Resources tab of
  a release, the objects a Helm command is about and the charts found on
  the install page, the Argo CD Applications and the Resources tab of an
  Application, the Access view, the automations, the port forwards, the
  files of a container and the Clusters page. Drag the edge of a column's
  header, or double click it to fit the column to what it holds. A table
  whose columns no longer fit scrolls sideways under its first column,
  with the wheel (Shift held, or a sideways turn) or the bar along its
  bottom; the smaller lists keep their columns inside them instead. The
  widths are kept for each table, for every cluster.
- A parameter of an automation can take several lines: `type: text`. The
  question before the run shows a field that grows with what is typed,
  where Enter starts a new line, for a SQL query or a script. The text
  reaches the command as one word, line ends included.

## 1.3.0

- Opening a big Helm release no longer freezes the window. A release
  whose Secret holds megabytes is decoded on a thread of its own, and
  what its panel shows (the objects and the text of a manifest of tens of
  thousands of lines) is made ready there too; meanwhile the panel shows
  a spinner and the list says "Reading…" in the release's row. The same
  goes for the preview of a chart on the install page. Small releases
  open at once, as before. On a release of 5 MB with a manifest of
  34,000 lines the window used to stop for over a second.
- An Argo CD Application has a **Diff** tab in its side panel: the
  resources that are not as Argo CD wants them, each with its lines, what
  the cluster has after a minus and what a sync brings after a plus. A
  resource that is not in the cluster yet, or no longer in the source,
  says so. It is the comparison Argo CD itself makes, so it leaves out
  what Argo CD was told to ignore and shows no value of a Secret. F8 and
  Shift+F8 walk the differences, each resource's lines can be copied, and
  long lines scroll sideways. It is read again when the Application
  changes, and it only reads, so it works on a read-only cluster too.
- The side panel of an Application marks the worse of its two states: one
  that is healthy and out of sync is amber, as its row in the list is,
  where it used to be green.
- The diff comes from Argo CD's own API server, which Plancia finds in the
  cluster and reaches over one connection through the cluster, without
  opening a port on this computer. That server wants a login of an Argo CD
  account: the cluster's settings have an **Argo CD** section for a token,
  or a user name and password, kept with the login of Prometheus.
- Helm charts can be installed from Plancia. **Install a chart**, in the
  Helm section, opens a page in three steps. *Chart*: a chart of a
  repository you added to Helm, found by searching them, with its
  versions to pick from, or anything else `helm install` takes (an
  `oci://` reference, a folder, an archive, a URL); the release's name
  and namespace, which Helm can create; whether the chart's hooks run and
  whether Helm waits until everything is ready. Repositories can be
  added, removed and updated from the page. *Values*: an editor for
  yours, beside the ones the chart comes with. *Preview*: what Helm would
  make of it, rendered without touching the cluster, as the difference
  between the values the chart would compute with and the ones it comes
  with, the manifest, and the hooks with the moments they run at. The
  command Helm will be given shows at the foot of the page; when Helm
  refuses, what it said stays on the page.
- Upgrading a release is the same page, in place of the old dialog, so an
  upgrade can be previewed too: the computed values and the manifest are
  set against the ones the release has now. The chart is still yours to
  give each time.
- An install, an upgrade, a rollback and an uninstall are followed while
  they run, on a page of their own: how long Helm has been at it, what
  Helm says line by line, and the objects of the release as they are in
  the cluster right now, the chart's hooks among them. What holds the
  command back is said at the top in plain words: an object that cannot
  be deleted because a finalizer keeps it, a pod that cannot pull its
  image or keeps crashing, a hook that does not end. You can go back to
  the releases while it runs; a strip there leads back. After an
  uninstall the page stays while objects of the release are still in
  the cluster, and when Helm fails it stays with what Helm said in full.
  While Helm waits for something that does not come up, the page says
  how long it will go on waiting.
- Quitting Plancia while a Helm command runs asks first: Helm ends with
  Plancia, and a command cut off halfway can leave its release pending.
- In every list of a release's objects, one that is being deleted says
  so, and names the finalizers that keep it.
- A release lists its hooks in its Summary, with how the last run of each
  ended.
- Removing a repository on the install page asks first, since it is
  removed from Helm on the computer and not only from Plancia; leaving
  the page with values you wrote asks before it drops them.
- A protected cluster asks a plain question before a chart is installed
  and before a release is upgraded, which used to ask nothing; a
  read-only cluster has neither.
- Logins are kept in the system keyring, no longer in a plain file: the
  Secret Service on Linux (GNOME Keyring, KWallet, KeePassXC) and the
  Keychain on macOS, as one entry named "Plancia logins". The logins
  that an earlier version wrote to `logins.toml` move into the
  keyring the first time this one starts, and the file is removed once the
  keyring holds them. Where there is no keyring, or it stays locked,
  `logins.toml` goes on being used as before; Settings, under Files, says
  where the logins are and why. `PLANCIA_KEYRING=off` keeps them in the
  file on purpose.
- Helm's private chart repositories and registries: a repository that
  wants a login gets a user name and a password when it is added, and a
  registry that charts are pulled from with `oci://` gets one under
  Registry logins on the install page. Plancia keeps these logins in the
  system keyring with its others, not in Helm's files, and lends them to
  each `helm` command it runs. A password is never among a command's
  arguments, in the command shown on the page or in what Helm prints.
- Every table sorts by a press on a column's header, as the lists of
  resources do: ascending, then descending, then back to its own order,
  with the same arrow in the header. New with this: Traffic paths, the
  Helm releases and the Resources tab of a release, the Argo CD
  Applications and the Resources tab of an Application (which gained a
  header), the Access view, the automations, the port forwards, the Files
  tab of a container and the Clusters page.
- A tree sorts level by level: in Traffic paths the entry points, under
  each its Services, under each Service its pods, and likewise in the
  Resources of a release and in the Access view. Nothing leaves the line
  it is under. Argo CD's groups keep their order by name and their
  Applications sort inside them; the Clusters page sorts inside
  Favourites and inside the others; in the Files tab directories stay
  first.
- A status column sorts by how much it asks for attention, in every list:
  errors first, then warnings, what is not known, what is on its way,
  what is fine and what is off, each group by its word. Before, the lists
  of resources sorted a status by its letters.
- Versions, ports and revisions sort by the numbers in them (1.9 before
  1.10), ready counts by the share that is ready, sizes by their bytes.
  Rows equal in the sorted column are ordered by name.

## 1.2.3

- A shell (in a container or on a node) has a menu on the right button:
  Copy, Paste, Select all and Clear. The menu key opens it too, and its
  rows can be walked with the arrows.
- Text copied from a shell keeps its shape: every line on a line of its
  own, a line the terminal wrapped as one line, tabs as tabs, and without
  the blanks a program pads its rows with. Before, the selection came out
  as one run of characters with no line breaks.
- Text pasted into a shell arrives as it was copied: as a bracketed paste
  where the program asks for one, so several lines are not run one by one
  and tabs do not complete names; elsewhere each line ends as the Enter
  key ends it. Before, line ends were sent as line feeds.
- Ctrl+Shift+C with nothing selected leaves the clipboard as it is.
- A log has a menu on the right button too: Copy, for the text that is
  selected, and Select all. The selection stays when the menu opens, and
  the menu key opens it as well.

## 1.2.2

- The menu of a list's row (right click) closes on a press anywhere in
  the window, not only in the list, and that press still does what it
  does there. The same holds for the Views, columns and More actions
  menus of a list.
- A node's name that is longer than its column on the cluster page is
  cut with an ellipsis, with the whole name in a tooltip, instead of
  running over the gauges beside it.

## 1.2.1

- The header of a list never squeezes its icon buttons: on a narrow page
  (the side panel open) Create resource, Choose columns and Refresh move
  into a More actions menu.
- Saved views: the applied view has its check at the left of its row in
  the Views menu, the Views group of the left menu shows a view's kind in
  words only where two views share a name, and the dialogs of views and
  pins look like the app's other questions.
- Create resource is a tab of the dock under the page, beside the logs
  and shells, instead of a dialog over the window: the cluster stays in
  reach while you write, and another object's YAML can be edited at the
  same time. The tab closes as any tab of the dock and asks before it
  drops a text that was typed in.
- A Secret's keys are checked as they are typed, and Save stays off until
  every key is right and something has changed.
- The result of Validate is green only when everything would be created;
  when objects that exist would be updated it says so in the info look.
- Saved views: Refresh has one name wherever it shows, the kind of a
  view that shares its name is never cut, and the row that shows the
  rest of the pins has a chevron.
- Traffic paths: a broken backend says what is wrong once, in its
  Status, and the badge stays on a closed entry point; a Service with
  only some endpoints ready is a warning. An entry point says its kind
  after its name and its host once, and the header counts paths.
- Access: the names a grant is limited to follow the resource, Granted
  by takes the free width, a binding whose role is missing has the mark
  of something unknown, and Open role and Open binding show only while
  the line has one. Check access is an icon in a pod's side panel.
- Files of a container: a copy is one compact line, and one that failed
  or left something out keeps its sentence in a tooltip; a link that
  leads nowhere offers neither view nor download. The question before a
  shell on a node names the cluster.

## 1.2.0

- Saved views: a list as it was arranged (namespaces, filter, columns
  with their order, widths and sort) is kept under a name from the Views
  button of its header and applied in one step, from there, from the
  Views group of the left menu or from the command palette. The button
  says when the list no longer matches the view; Save changes updates
  it. A view belongs to its cluster or, with In every cluster, to all of
  them; namespaces a cluster does not have are left out there.
- Pinned resources: Pin, in the menu of a row and in the side panel (of
  a Helm release too), keeps one object in the Pinned group of the left
  menu, with its namespace and how it stands. A press opens it. An
  object that is gone stays, marked missing, until the pin is taken off.
- Create resource (Cluster menu, the + of a list's header, the command
  palette, Ctrl+N): a YAML editor that starts from a template. There are
  starter templates for the common kinds, filled with the namespace of
  the view, and the text can be kept as a template of your own. A .yaml,
  .yml or .json file dropped on the window, or opened from the dialog,
  goes the same way, with every document in it. Validate is the server's
  dry run; Apply creates each object, or brings an existing one to what
  the text says, custom kinds included, and says how each document went.
- A Secret's values in the side panel: hidden until asked for, one by one
  or all, copied decoded, and edited as text of several lines. Keys can
  be added, renamed and removed. Only what changed is sent, values that
  are not text are kept as they are, and a Secret that changed in the
  cluster meanwhile is not overwritten.
- Both keep to protected and read-only clusters: Apply and Save ask for a
  protected cluster's name, and in a read-only cluster nothing is created
  or edited.
- Access: a new view under Access Control shows what a service account,
  a user, a group or you may do in the cluster, from its roles and
  bindings: by scope and resource, with the verbs, the role and binding
  that grant each, and marks on dangerous grants (cluster-admin,
  wildcards, reading secrets, exec, escalate, bind, impersonate). "Can
  it...?" asks the API server one question and shows Allowed or Denied
  with the reason. Check access on a service account, or on a pod for
  the account it runs as, opens the view on it. It only reads and asks,
  so it works on a read-only cluster.
- Traffic paths, a new view under Network: every Ingress and Gateway API
  route of the chosen namespaces opens into the Services its rules send
  to, with host, path and port, and each Service into the pods behind
  it. A route says which Gateway and listener it is attached to, also
  when it reaches them through a ListenerSet, and a host with TLS
  declared reads `https://`.
- The view flags what stops traffic, on the line and on the closed entry
  point above it: a Service that does not exist, a port the Service does
  not have, a Service with no endpoints or with none ready, a selector
  that matches no pods, a backend in another namespace that no
  ReferenceGrant allows. Only problems keeps the lines with something
  wrong. The view only reads.
- The list of Services has an Endpoints column that warns of a Service
  without endpoints, or with none ready.
- The side panel of a Service says which Ingresses and routes reach it,
  with host and path (Reached by, in place of the Ingresses and routes
  of its Related section); that of an Ingress or a route shows its path.
- Files of a container: Files, in the menu and the side panel of a pod,
  opens a tab of the dock that lists a directory of the container, with
  sizes, permissions and dates. Directories and whole files are copied to
  this computer, files and folders of this computer are copied into the
  container, and a small text file can be looked at in place. Copies show
  their progress and can be cancelled. It works the way `kubectl cp`
  does, with the `ls` and `tar` of the image.
- Shell on node, in the menu and the side panel of a node: a root shell
  on the node in the dock, through a privileged pod that is deleted when
  the shell ends. Its image and namespace are in the Settings.
- Uploads and node shells are off on a read-only cluster; on a protected
  one an upload asks first and a node shell asks for the cluster's name.

## 1.1.0

- Protected clusters: a cluster can be marked as protected (production)
  in its settings or from the menu of its tile. Its tile is red with a
  shield and the title bar says Protected. Deleting, draining a node,
  rolling back, uninstalling, a sync that prunes, applying edited YAML
  and turning the protection off ask for the cluster's name to be typed
  first; a restart, cordoning, scaling to zero and every automation ask
  a plain question.
- Read-only clusters: a second setting turns every change to a cluster
  off. The commands are disabled and say why, and a change that is tried
  all the same is refused before it is sent. Logs and port-forwards work.
  Turning it off asks first.
- Flux, cert-manager and the Gateway API each have a section of the left
  menu in a cluster that has them installed, and Autoscaling one in every
  cluster, with KEDA's kinds where KEDA is installed. Their rows open
  like any other: a Flux source into its Kustomizations and Helm releases
  and what those applied; a Certificate into its requests, orders and
  challenges; a Gateway class into Gateways, listeners, routes and
  Services; a ScaledObject into its autoscaler and workload.
- Lists say what matters for each kind: Flux's Ready, Reconciling, Stalled
  or Suspended with revision and message; when a certificate expires and
  whether its renewal is overdue; a Gateway's and a route's Accepted and
  Programmed; an autoscaler's metrics as reading against target.
- New commands in the row menu: Reconcile, Reconcile with source, Suspend
  and Resume for Flux; Renew for a Certificate; Pause and Resume
  autoscaling for KEDA. Suspend, Renew and Pause ask first.
- Suspending a CronJob or a Job asks first too.
- The autoscalers moved from Config to Autoscaling.
- The log viewer reads a log for a range of time: the last lines, the
  last minutes or hours, everything, or between two moments.
- Lines that are JSON objects can show as their fields, be filtered by
  the values of a field, and have fields left out.
- Highlights colour the lines or the text that match a pattern; they are
  kept in the settings.
- The search of a log takes a regular expression between slashes, and a
  search can be saved under a name with its field filters.
- The lines that show can be saved to a file, as text or as JSON Lines.
- The times of a log show in local time, and a range is typed in local
  time; a saved file keeps the server's timestamps in UTC.
- **Fleet.** A page that shows every open cluster side by side, the ones
  with problems first: nodes ready, failing pods, OOM kills, pending
  pods, CPU and memory, the version of Kubernetes. Pods are counted in
  the whole cluster, and a pending pod is not a failing one. From the
  cluster bar, View > Fleet, the command palette or Ctrl+Shift+F; the
  name and each figure lead into the cluster.
- Port forwards can be saved for a cluster and start by themselves every
  time it connects. The new Port forwards view, under Network, lists the
  saved and the running ones with their state, and starts, stops, edits
  and deletes them.
- A port can be forwarded from a Service as well as from a pod; a forward
  to a Service finds a ready pod, and a forward whose pod goes away waits
  and finds another, on the same local port.
- A forward can have a fixed local port and a name, and opens in the
  browser as http or https.
- The columns of a list can be put in another order by dragging their
  headers; a line marks where the column will go and Escape gives the
  drag up. The order is kept for each kind with the widths and the
  hidden columns, and Reset columns in the column chooser brings back
  the columns as they come.
- The pointer no longer stays busy after Plancia is started from the
  applications menu on a Wayland desktop: Plancia now tells the desktop
  that it has started. (1.0.1 changed the menu entry for this, which was
  not what the desktop was waiting for.)

## 1.0.2

- A new application icon, Notte: the compass needle in a dark hexagon with
  an ember edge, on the window, in the applications menu and in the
  packages, and its own rounded tile on macOS.
- The system tray has a drawing of its own, made for a panel's few
  pixels: a larger needle and no fine detail.

## 1.0.1

- The pointer no longer stays busy for a while after Plancia is started
  from the applications menu: the menu entry asked the desktop to wait
  for a start-up notification that Plancia never sent.
- A build that is not installed gives the system tray its icon as a
  picture, so the tray does not look for an icon by a name it cannot find.

## 1.0.0

The first release. Plancia is a native Kubernetes desktop UI for Linux,
with a first build for macOS.

- **Clusters.** Every context of your kubeconfig, several open at once,
  favourites, names of your own, extra kubeconfig files.
- **Resources.** Every kind the cluster serves, built in or custom, as a
  live list: filter, sort, columns you arrange, selection, one namespace
  choice for the whole cluster. Any row expands into what it is related
  to, with the state of the pods under it and OOM kills marked.
- **One resource.** Properties, conditions, events, related resources and
  YAML.
- **YAML editor.** Indenting, undo and redo, folding, find and replace,
  the fields of the kind offered as you type, what is wrong marked in
  place (also what the server refused), validation by the server, and
  apply, also with Ctrl+S.
- **Operations.** Delete, scale, restart, pause and resume, suspend,
  trigger a CronJob, cordon and drain; logs of a pod or of a whole
  workload; a shell in a container; port-forwards.
- **Cluster overview.** Health, capacity against requests, limits and
  usage, a honeycomb of the pods, problems with OOM kills first, top
  consumers; history from Prometheus where the cluster has one.
- **Helm.** Releases read without the `helm` command; history, values,
  manifest, differences between revisions; roll back, upgrade and
  uninstall through `helm`.
- **Argo CD.** Applications with sync and health; sync, refresh, stop and
  roll back.
- **Automations.** Saved commands that run on this computer, in a
  container, in a temporary pod or in a debug container, on one resource
  or on many, each run recorded.
- **Command palette.** Ctrl+K goes to any view, cluster or namespace and
  runs any command, any action on the selected rows and any automation.
- **System tray** (Linux). Closing the window keeps Plancia running with
  an icon in the tray; a setting turns it off.
- **Packages.** `.deb`, `.rpm` and an archive with an installer for Linux,
  with the application icon and menu entry; a disk image for macOS.

Known limits of 1.0: the macOS app is not signed and has no tray icon or
system menu bar; Windows is not supported; installing Helm charts and the
rendered diff of Argo CD are not there yet.
