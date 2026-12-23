# Icons

## The rule

If something needs an icon that is missing, the icon is designed and added to
the design system first, and only then used. Nobody draws an icon ad hoc or
pulls one in from elsewhere while building a feature.

- Every icon is a file under `assets/icons/` and a variant of `Icon` in
  `crates/plancia-ui/src/icon.rs`. That table is the only place that names
  icon files.
- Code that maps a use to an icon does it by file name through
  `Icon::by_name` (`crates/plancia/src/icons.rs` for sections and kinds). A
  name that is not bundled yet gives no icon and the label shows alone; when
  the file and its variant are added, the icon appears with no change at the
  call site.
- In a list where only some entries have an icon, the others keep the
  slot empty, so labels stay aligned.
- Sizes: 16 px before a label, 20 px in the cluster rail, in the colour of
  the label, with an 8 px gap.

## Sources

| Folder | What | Licence |
|---|---|---|
| `assets/icons/lucide/` | [Lucide](https://lucide.dev) 1.66.0, stroke width set to 1.5 | ISC, `assets/icons/LICENSE` |
| `assets/icons/plancia/` | Drawn for Plancia in the same style: 24 by 24, no fill, 1.5 px round strokes | project licence |

## Bundled now

Lucide (140): the icons of the design system's set, all from the
`lucide-static` 1.66.0 package on npm. The conversion to the bundled format
(no licence comment, no `class`, stroke width 1.5) reproduces the files that
were here before byte for byte.

Plancia (13): pod, deployment, replica-set, stateful-set, daemon-set, job,
cron-job, oom-killed, drain, window-restore, zoom-reset (the magnifier of
Lucide's zoom icons with a 1 in the lens), star-filled (Lucide's star path
with a fill), and gateway (an archway on two feet with an arrow passing
through).

The logo is under `assets/logo/`: `plancia-mark-16.svg` for dark grounds,
`plancia-mark-16-on-light.svg` for light ones, the application icons
`plancia-app-icon-linux.svg` and `plancia-app-icon-macos.svg` (the Notte
icon: a night-blue hexagon with an ember edge and a faceted needle), and
`plancia-tray-icon.svg`, the same mark drawn for the 16 to 32 pixels of a
panel, with a larger needle and flat colours, and
`plancia-menu-bar-icon.svg`, that drawing in one ink for the menu bar of
macOS, which takes it as a template and colours it itself. The window icon
is the Linux app icon and the icon in the system tray is the tray icon, both rasterised
at start with resvg; the tray is given pictures and no icon name, so it
never shows the finer application icon. The Linux packages install the
Linux app icon as the icon named `plancia` of the desktop's icon theme,
which is where a Wayland desktop takes the icon of the task switcher from.
The macOS package draws the macOS icon into an `.icns` when it is built
(`crates/plancia/examples/render_icon.rs`). The files come from the design
system without the provenance record they carry there. No PNG or ICO is
kept in the repository.

Every name in the mapping below is bundled.

## Mapping

### Resources

| Use | Icon |
|---|---|
| Cluster overview | layout-dashboard |
| Cluster | boxes |
| Node | server |
| Namespace | square-dashed |
| Events | activity |
| Workloads group | layers |
| Pod | pod |
| Deployment | deployment |
| ReplicaSet | replica-set |
| StatefulSet | stateful-set |
| DaemonSet | daemon-set |
| Job | job |
| CronJob | cron-job |
| Container | container |
| Image | package |
| ConfigMap, Config group | file-cog |
| Secret | key-round |
| HorizontalPodAutoscaler | scaling |
| ResourceQuota | gauge |
| LimitRange | ruler |
| Network group | network |
| Service | waypoints |
| Ingress | door-open |
| Endpoints | route |
| NetworkPolicy | shield |
| Storage group | database |
| PersistentVolumeClaim | hard-drive-download |
| PersistentVolume | hard-drive |
| StorageClass | cylinder |
| Access control group | lock |
| ServiceAccount | user-round-cog |
| Access view (what a subject can do), Check access | user-round-check |
| Role, ClusterRole | id-card |
| RoleBinding, ClusterRoleBinding | link |
| Custom resources | puzzle |
| Helm | ship-wheel |
| Argo CD | refresh-ccw-dot |
| Automations | workflow |
| Metrics, Prometheus | chart-line |
| CPU | cpu |
| Memory | memory-stick |
| Labels | tag |
| OOM-killed marker | oom-killed |

### Actions

| Use | Icon |
|---|---|
| Logs | scroll-text |
| Shell | terminal |
| Edit | pencil |
| Delete | trash-2 |
| Restart | rotate-cw |
| Scale | chevrons-up-down |
| Port forward | cable |
| Copy | copy |
| Paste | clipboard-paste |
| Select all | text-select |
| Clear (the screen of a shell) | eraser |
| Save (a port-forward, a search, a view) | save |
| YAML | braces |
| Roll back | undo-2 |
| Revision history | history |
| Run, resume | play |
| Pause, suspend | pause |
| Stop | square |
| Cordon | ban |
| Download | download |
| Upload, apply file | upload |
| Context | plug |
| Connect | plug-zap |
| Disconnect | unplug |
| Refresh | refresh-cw |
| Add, create resource (the header button, the menu row, its tab of the dock), add a key | plus |
| Open a file from this computer (Create resource) | folder-open |
| Remove a key, delete a template | trash-2 |
| Template: the saved and starter templates of Create resource, Save as template | layout-template |
| Debug container | bug |

### Interface

| Use | Icon |
|---|---|
| Search | search |
| Filter | list-filter |
| Sortable column | arrow-up-down |
| Sorted ascending | arrow-up |
| Sorted descending | arrow-down |
| Choose columns | columns-3 |
| Expand row, submenu | chevron-right |
| Drop-down, open row of a tree, collapse the dock | chevron-down |
| Expand the dock | chevron-up |
| Back | arrow-left |
| Forward | arrow-right |
| Close | x |
| Selected, done | check |
| More actions | ellipsis |
| Favourite | star |
| Pin | pin |
| Unpin | pin-off |
| Saved view, saved search | bookmark |
| Open externally | external-link |
| Show | eye |
| Hide | eye-off |
| Expand panel | maximize-2 |
| Toggle sidebar | panel-left |
| Toggle detail panel | panel-right |
| Zoom in | zoom-in |
| Zoom out | zoom-out |
| Reset zoom | zoom-reset |
| Settings | settings |
| Shortcuts | keyboard |
| Documentation | book-open |
| Help | circle-help |
| Light theme | sun |
| Dark theme | moon |
| System theme | monitor |
| Loading | loader-circle |
| Age, time | clock |
| Health | heart-pulse |
| Success message | circle-check |
| Error message | circle-alert |
| Warning message | triangle-alert |
| Info message | info |

### Window, shell and kinds added by design review 1

| Use | Icon |
|---|---|
| Minimise window | minus |
| Maximise window | square |
| Restore window | window-restore |
| Favourite, set | star-filled |
| Favourite, not set | star |
| Catalog, home | layout-grid |
| Import kubeconfig | import |
| Quit | log-out |
| Clusters (View menu) | boxes |
| Fleet (cluster bar, View menu, command palette) | heart-pulse |
| About | info |
| Close cluster | unplug |
| Open cluster | plug-zap |
| Reload kubeconfig | refresh-cw |
| Tile menu: Connect | plug-zap |
| Tile menu: Disconnect | unplug |
| Tile menu: Add to favourites | star |
| Tile menu: Remove from favourites | star-filled |
| Tile menu: Move up | arrow-up |
| Tile menu: Move down | arrow-down |
| Tile menu: Rename | pencil |
| Tile menu: Settings | settings |
| The corner of a protected cluster's tile (the tick of shield-check fills in at that size) | shield |
| Tile menu: Protected; the Protected badge of the title bar; the name field of a confirmation | shield-check |
| Tile menu: Read-only; the corner of a read-only cluster's tile, also when it is protected too; the Read-only badge of the title bar; the note beside disabled commands | lock |
| Cluster menu: Hide, after the separator | eye-off |
| Cluster menu: Remove from kubeconfig, last, in danger-text (the one row that edits a kubeconfig file) | file-x |
| EndpointSlice | route |
| PodDisruptionBudget | shield-check |
| PriorityClass | list-ordered |
| RuntimeClass | cog |
| Lease | timer |
| MutatingWebhookConfiguration, ValidatingWebhookConfiguration | webhook |
| IngressClass | signpost |
| A custom resource kind | component |
| Any other built-in kind | box |

### Trees (M2)

A line of a tree starts with the icon of its kind from the Resources table
above: a container with `container`, a custom resource with `component`,
a built-in kind without its own with `box`. The OOM badge uses
`oom-killed`. M2 needed no icon that the set did not have.

### Operations (M3)

The row menu uses the action icons above: `scroll-text` Logs, `terminal`
Shell, `chevrons-up-down` Scale, `rotate-cw` Restart, `pause` and `play`
for pausing, suspending, resuming and triggering, `ban` Cordon, `play`
Uncordon, `trash-2` Delete, and `pencil` for editing the YAML. Drain uses
`drain`, drawn for Plancia: a node open at the bottom with an arrow
carrying its contents out.

### Flux, cert-manager, Gateway API and autoscalers

These sections came after 1.0, and their icons with them: eighteen from
Lucide and `gateway`, drawn for Plancia. A listener of a Gateway, a line
of the tree that is a part of its Gateway and not an object, has no icon,
as the rows of a list have none; `ear`, bundled for it at first, was
dropped again after the design review.

| Use | Icon |
|---|---|
| Flux section | waves |
| Kustomization | blocks |
| HelmRelease | ship-wheel |
| GitRepository | git-branch |
| OCIRepository | package |
| HelmRepository | library |
| HelmChart | file-stack |
| Bucket | archive |
| ImageRepository, ImagePolicy, ImageUpdateAutomation | package-search |
| Alert | bell |
| Provider | send |
| Receiver | webhook |
| Reconcile, Reconcile with source | refresh-cw |
| cert-manager section, Certificate | award |
| CertificateRequest | file-badge |
| Order | clipboard-list |
| Challenge | flag |
| Issuer, ClusterIssuer | stamp |
| Renew a certificate | calendar-sync |
| Gateway API section, Gateway | gateway |
| GatewayClass | signpost |
| HTTPRoute, GRPCRoute, TCPRoute, TLSRoute, UDPRoute | split |
| ReferenceGrant | ticket |
| Autoscaling section, HorizontalPodAutoscaler, ScaledObject, ScaledJob | scaling |
| TriggerAuthentication, ClusterTriggerAuthentication | key-square |

### Files of a container and the node shell (1.2.0)

| Use | Icon |
|---|---|
| Files (row menu, side panel), the Files tab of the dock | folder-open |
| A directory in the list, and a link to one | folder |
| Everything else in the list: a file, a link to one, a device | file |
| Up one directory | corner-left-up |
| Refresh the directory | refresh-cw |
| Download (a row, the directory on screen, a running download) | download |
| Upload files, a running upload | upload |
| Upload folder, always beside its words | folder-up |
| Look at a file | eye |
| Shell on node (row menu, side panel) | terminal |
| The tab of a node shell in the dock | server |

### The log viewer (after 1.0)

The controls of a log are words, as they were (Follow, Previous, Times,
Wrap), so the new ones are too: Searches, Range, JSON, Fields, Highlights.
Icons from the set: `download` saves the lines to a file, `trash-2`
removes a highlight or a saved search, `plus` adds a highlight, `x` closes
the column and takes a filter off, `chevron-right` and `chevron-down` open
and close the values of a field.

### Traffic paths

| Use | Icon |
|---|---|
| Traffic paths view | spline |

`spline` (Lucide, added to the design system for this view) is two points
joined by one curve: a single path from where traffic enters to where it
lands. It stands for the Traffic paths view only: its entry in the
Network group, the command palette and its empty states. It stays apart
from `split`, the fork of a route, from `route`, which is Endpoints, and
from `waypoints`, a Service. The lines of the tree keep the icons of
their kinds: `door-open` an Ingress, `split` a route, `waypoints` a
Service, `pod` a pod. The badge of a closed entry point with something
wrong behind it uses `circle-alert`, the icon of an error message.

### Port forwards

The Port forwards entry of the Network group and its empty state use
`cable`. The buttons of the view: `play` Start, `square` Stop,
`external-link` Open in browser, `copy` Copy address, `pencil` Edit,
`trash-2` Delete. In the side panel of a pod or a Service: `external-link`
and `square` beside the local address, `rotate-cw` to try a failed forward
again. Save, in the header and in the side panel, uses `save`, added to
the set for it.

### Shell context menu

A right-click in a shell (in a container or on a node) opens Copy, Paste,
Select all and Clear. `copy` is Copy; `clipboard-paste`, `text-select` and
`eraser` were added to the set for the other three. `eraser` and not
`trash-2`: Clear empties what the terminal shows and remembers and deletes
nothing in the cluster.

A right-click in a log opens Copy and Select all, with the same `copy`
and `text-select`.

### Access (1.2.0)

The Access entry of the Access Control group and of the command palette,
its empty states and the Check access command (row menu of a service
account, side panel of a service account or a pod) use `user-round-check`,
added to the set for it; `shield-check` stays with protected clusters and
PodDisruptionBudgets. In the list: `boxes` for Cluster-wide, `square-dashed`
for a namespace, `id-card` for a role that grants a line, `link` for a
binding whose role is missing. Buttons: `id-card` Open role, `link` Open
binding, `refresh-cw` read again; `search` in the filter and in its "No
match" state; `triangle-alert` where the service accounts cannot be listed.

## Gaps

No use in the app is without an icon in the set: the stand-ins the
integrations started with, and the earlier ones (`minimize-2`, the
hand-drawn `clusters` and outline star), are gone.

Saved views use `bookmark` (the Views group of the left menu, the views
control of the view header, the views of the command palette) and pins use
`pin` (Pin, the Pinned group) and `pin-off` (Unpin, in the row menu and
the side panels); `bookmark` and `pin-off` were added to the set for
them. In the views menu `save` is Save changes and `plus` Save as new
view: a bookmark is the thing saved, `save` the action. No row or group
of buttons shows two of star, pin, bookmark and save.

Asked of the design system, not drawn here: `highlighter` for highlights,
should the controls of a log become icons (`bookmark`, now bundled, is
the one for saved searches). Until then both are the words Searches and
Highlights.

Bundled and not used yet: the action and interface icons for features that
do not exist yet (logs, shell, edit, delete, scale and so on), and
`maximize-2` (Expand panel).

An icon keeps its resting colour when its row is hovered, and an entry
without an icon keeps the slot empty so labels line up; both are accepted
by the design.
