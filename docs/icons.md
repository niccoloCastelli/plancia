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

Lucide (94): the 78 icons of the design system's set, the 14 that were
bundled before it, and two stand-ins (`minus`, `minimize-2`; see "Gaps").
They were taken from the `lucide-static` 1.66.0 package on npm; the
conversion to the bundled format (no licence comment, no `class`, stroke
width 1.5) reproduces the files that were already here byte for byte.

Plancia (10): pod, deployment, replica-set, stateful-set, daemon-set, job,
cron-job, oom-killed, and the stand-ins star-filled and clusters.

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

Nothing below has an icon in the design system's set. Each needs one
designed (or an existing one confirmed) before it is used.

### Filled by a stand-in today

These were added while the title bar and the cluster rail were built, before
the rule above. Replacing the file is all it takes.

| Use | Where | Stand-in |
|---|---|---|
| Minimise window | Title bar | Lucide `minus` |
| Maximise window | Title bar | Lucide `maximize-2` (in the set as "Expand panel") |
| Restore window | Title bar, when the window is maximised | Lucide `minimize-2` |
| Favourite, set | Star in the catalog | `plancia/star-filled`, drawn in this repo |
| Catalog, home | Top of the cluster rail | `plancia/clusters`, drawn in this repo |

### Shown as text only

| Use | Where |
|---|---|
| Import kubeconfig | File menu, button on the Clusters page |
| Quit | File menu |
| Clusters (go to the catalog) | View menu |
| About | Help menu |
| PodDisruptionBudget | Sidebar, Config group |
| PriorityClass | Sidebar, Config group |
| RuntimeClass | Sidebar, Config group |
| Lease | Sidebar, Config group |
| MutatingWebhookConfiguration | Sidebar, Config group |
| ValidatingWebhookConfiguration | Sidebar, Config group |
| IngressClass | Sidebar, Network group |
| A custom resource kind (generic) | Sidebar, Custom Resources group |
| A built-in kind no section lists (generic) | Sidebar, Custom Resources group, "Other built-in kinds" |

An entry without an icon keeps the icon's slot empty, so its label lines up
with its neighbours.

### Chosen here, to confirm

| Use | Where | Icon used |
|---|---|---|
| Close cluster | File menu, rail menu | `unplug` (Disconnect) |
| Open cluster | Rail menu | `plug-zap` (Connect) |
| Reload kubeconfig | File menu | `refresh-cw` (Refresh) |
| EndpointSlice | Sidebar, Network group | `route` (Endpoints) |
| Add to or remove from favourites | Rail menu | `star` |
