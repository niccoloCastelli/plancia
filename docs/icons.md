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
- A list shows icons only when every one of its items has one, so a
  half-iconed menu never appears.
- Sizes: 16 px before a label, 20 px in the cluster rail, in the colour of
  the label, with an 8 px gap.

## Sources

| Folder | What | Licence |
|---|---|---|
| `assets/icons/lucide/` | [Lucide](https://lucide.dev) 1.66.0, stroke width set to 1.5 | ISC, `assets/icons/LICENSE` |
| `assets/icons/plancia/` | Drawn for Plancia in the same style: 24 by 24, no fill, 1.5 px round strokes | project licence |

## Bundled now

Lucide (34): arrow-down, arrow-up, book-open, check, chevron-down,
chevron-right, circle-alert, circle-check, copy, download, ellipsis,
external-link, eye, info, link, lock, maximize-2, minimize-2, minus, monitor,
moon, panel-left, panel-right, pencil, plus, refresh-cw, search, settings,
sun, tag, triangle-alert, undo-2, upload, x.

Plancia (11): pod, deployment, replica-set, stateful-set, daemon-set, job,
cron-job, oom-killed, and the stand-ins star, star-filled, clusters (see
"Gaps" below).

## Still to add from Lucide 1.66.0

These are in the design system's set and in the mapping below, but their
files are not in the repository yet:

activity, arrow-left, arrow-right, arrow-up-down, ban, boxes, braces, bug,
cable, chart-line, chevrons-up-down, circle-help, clock, columns-3,
container, cpu, cylinder, database, door-open, eye-off, file-cog, gauge,
hard-drive-download, hard-drive, heart-pulse, history, id-card, key-round,
keyboard, layers, layout-dashboard, list-filter, loader-circle, memory-stick,
network, package, pause, pin, play, plug-zap, plug, puzzle, refresh-ccw-dot,
rotate-cw, route, ruler, scaling, scroll-text, server, shield, ship-wheel,
square-dashed, square, star, terminal, trash-2, unplug, user-round-cog,
waypoints, workflow.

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
| Add | plus |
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
| Drop-down | chevron-down |
| Back | arrow-left |
| Forward | arrow-right |
| Close | x |
| Selected, done | check |
| More actions | ellipsis |
| Favourite | star |
| Pin | pin |
| Open externally | external-link |
| Show | eye |
| Hide | eye-off |
| Expand panel | maximize-2 |
| Toggle sidebar | panel-left |
| Toggle detail panel | panel-right |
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

## Gaps: uses with no icon in the set

These uses have no icon in the design system's set. The first five are
filled by stand-ins that were added while the title bar and the cluster rail
were built, before the rule above; each should be designed, or confirmed,
and its file replaced.

| Use | Where | Now |
|---|---|---|
| Minimise window | Title bar | Lucide `minus` (not in the set) |
| Maximise window | Title bar | Lucide `maximize-2` (in the set as "Expand panel") |
| Restore window | Title bar, window maximised | Lucide `minimize-2` (not in the set) |
| Favourite, set | Star in the catalog | `plancia/star-filled`, drawn in this repo |
| Catalog, home | Top of the cluster rail | `plancia/clusters`, drawn in this repo |
| Favourite, not set | Star in the catalog | `plancia/star`, drawn in this repo; to be replaced by Lucide `star` |
| Import kubeconfig | File menu, catalog button | Text only |
| Reload kubeconfig | File menu, catalog button | Text only (`refresh-cw` would fit) |
| Close cluster | File menu, rail menu | Text only |
| Quit | File menu | Text only |
| About | Help menu | Text only |
